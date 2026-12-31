<div align="center">

<img src="assets/branding/app-icon.png" width="112" height="112" alt="CLANNAD Remake">

# CLANNAD Remake

**School Arc · After Story · Tomoyo After**　—　*Where our story begins on the cherry blossom slope*

<p>
  <a href="README.md">简体中文</a>　|　<strong>English</strong>
</p>

<p>
  <a href="https://clannadre.pages.dev">
    <img src="https://img.shields.io/badge/Website-clannadre.pages.dev-E88CA5?style=flat-square&logo=cloudflarepages&logoColor=white" alt="Website">
  </a>
  <a href="https://github.com/MuRongxin/CLANNAD-remake/releases">
    <img src="https://img.shields.io/github/v/release/MuRongxin/CLANNAD-remake?style=flat-square&label=Release&color=5B8DEF" alt="Latest Release">
  </a>
  <a href="#download-and-installation">
    <img src="https://img.shields.io/badge/Platforms-Linux%20%7C%20Windows%20%7C%20Android%20%7C%20macOS%20%7C%20iPad%20%7C%20Switch-3B4252?style=flat-square" alt="Platforms">
  </a>
  <a href="#building-from-source">
    <img src="https://img.shields.io/badge/Built%20with-Rust%202024%20%C2%B7%20wgpu-CE422B?style=flat-square&logo=rust&logoColor=white" alt="Rust">
  </a>
  <a href="https://github.com/MuRongxin/CLANNAD-remake/releases/tag/expansion-tomoyo-after-r1">
    <img src="https://img.shields.io/badge/Expansion-Tomoyo%20After-7C6FD6?style=flat-square" alt="Tomoyo After">
  </a>
</p>

<p>
  <a href="#download-and-installation">Download</a>　·　
  <a href="#first-launch">First Launch</a>　·　
  <a href="#reading-and-gallery">Reading &amp; Gallery</a>　·　
  <a href="#artwork-and-hd-packs">Artwork &amp; HD Packs</a>　·　
  <a href="#expansions-and-updates">Expansions &amp; Updates</a>　·　
  <a href="#building-from-source">Build from Source</a>
</p>

<br>

<img src="assets/art/hill.png" width="840" alt="Cherry Blossom Slope">

<sub><em>Morning sunlight filters through pale pink blossoms, casting soft violet-blue tree shadows across the slope.</em></sub>

</div>

<br>

> [!IMPORTANT]
> **CLANNAD Remake does not include any original game assets from *CLANNAD*. You must own and supply a legal copy of the original game** (the Official Chinese edition is currently supported).
>
> This is an unofficial, fan-made open-source runtime and UI rewrite built in **Rust**, featuring redrawn artwork, Chinese/Japanese bilingual reading, a full interactive story timeline, local achievements, signed in-game updates, and standalone support for the *Tomoyo After* expansion.

---

## Highlights

<table>
  <tr>
    <td width="50%" valign="top">
      <strong>🎨 Seamless Redrawn / Original Art Switching</strong><br>
      Includes all 1,617 redrawn Q98 standard illustrations and lets you switch back to the original 4:3 <code>g00</code> artwork mid-scene while sharing saves. Optional 2× / 4× HD art packs are available separately.
    </td>
    <td width="50%" valign="top">
      <strong>🗣️ Bilingual Text &amp; Voice Replay</strong><br>
      Switch freely between Simplified Chinese, Japanese, or dual-line bilingual display with independent font sizing. Open the reading log anytime to replay original voice lines or jump back to an earlier line.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <strong>🗺️ Interactive Full-Story Timeline</strong><br>
      Explore all <strong>6,700 scenes</strong> and <strong>310 choices</strong> across the School Arc and After Story on one zoomable map. Converging paths remember how you arrived; double-click any node to play from there.
    </td>
    <td width="50%" valign="top">
      <strong>🎬 Lossless 1080p Ending · Single-File Releases</strong><br>
      Streams the lossless 1080p H.264 TV ending directly with zero temporary files, keeping Linux, Windows, and Android releases under 2 GB as single-file packages without multi-volume archives.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <strong>🌸 Standalone Expansion: <em>Tomoyo After</em></strong><br>
      Unlocks in <strong>Extras</strong> after completing Tomoyo's main-story route, with completely isolated saves, timeline, music room, and CG gallery, plus online installation and incremental updates.
    </td>
    <td width="50%" valign="top">
      <strong>🔄 Signed Updates &amp; P2P Acceleration</strong><br>
      Ed25519-signed manifests, pre-activation save-compatibility dry runs for story patches, automatic rollback on failed boot verification, and a unified HTTPS / BitTorrent P2P downloader.
    </td>
  </tr>
</table>

---

## Download and Installation

Get builds from the **[Official Download Site][site]** (recommended — provides direct links, magnet links, and `.torrent` files) or **[GitHub Releases][game-release]**.

- Regular releases ship **single-file packages for Linux, Windows, and Android** (ready to use without merging split volumes).
- For **macOS and iPad**, pick the most recent historical release on [GitHub Releases][game-release] that includes your platform.

| Platform | Package Format | Install & Launch |
| :--- | :--- | :--- |
| **Windows 10 / 11** (`x64`) | Single `.zip` | Extract the full ZIP keeping all accompanying files intact, then launch `clannad-remake.exe`. [Windows Guide][windows-guide] |
| **Linux** (`x86_64`) | Single `.tar.gz` | Extract and run `./clannad-remake` from the extracted folder. If permissions are missing, run `chmod +x clannad-remake tools/ffmpeg`. [Linux Notes](packaging/linux/README.txt) |
| **Android 7.0+** (`ARM64`) | Single `.apk` | Transfer and install the APK. Future updates signed with the same key install over the existing app while keeping saves. |
| **macOS** (`Apple Silicon`) | Historical split archive (Experimental) | Extract `darwin-arm64.zip` and open `CLANNAD.app` in Finder. Ad-hoc signed only (not Apple notarized). |
| **iPadOS 15+** (`ARM64`) | Historical IPA + resource volumes | Download the unsigned IPA and all `ios-arm64-resources` volumes from the same build. Sideload/sign the IPA and extract `standard.pak`. |
| **Nintendo Switch** (Experimental) | Offline build / SD card | Not yet verified on retail hardware. See the [Switch Guide][switch-guide] first. |

> [!TIP]
> - **Split archives** (historical macOS / iPad builds only): Place **all volumes from the same version and platform** (`.7z.001`, `.7z.002`, …) in the same folder and extract `.7z.001` once with 7-Zip.
> - **Checksum verification**: `SHA256SUMS.txt` covers directly downloaded single packages, APKs, IPAs, and split volumes; `ORIGINAL-SHA256SUMS.txt` covers extracted full archives and iPad's `standard.pak`.

---

## First Launch

> [!TIP]
> If you installed the original game via Steam, right-click *CLANNAD* in your library and choose **Manage → Browse local files**. That folder is the **original game root directory** you need to select—keep the entire directory intact (`dat`, `g00`, `mov`, `bgm`, `koe`, and `wav`).

- **Windows / Linux / macOS**: Launch the remake, click **Select Folder** in the title-screen setup wizard, and point it to your original game folder (or paste the path and click **Check Folder**).
- **Android**: Copy the complete original game folder from your computer to your device first, then tap **Select Folder** inside the app and grant access.
- **iPad**: Using the **Files** app, place the full original game folder inside `On My iPad / CLANNAD` alongside the matching `standard.pak` (or import via the setup wizard). If prompted to restart, swipe the app closed and reopen it.

Once verified, the game starts automatically and remembers the path (iPad always reads from `On My iPad / CLANNAD`). By default, files are read directly in read-only mode; enabling **Asset Acceleration** in setup copies needed assets in the background for faster loading (uses extra disk space; keep the original folder if you plan to switch to original artwork).

<details>
<summary><strong>Verification failed or need to change the original folder?</strong></summary>

- **Missing resources error**: Make sure you selected the top-level directory containing `dat`, `g00`, etc., rather than a subfolder.
- **Opening soundtrack decode failed**: You can still enter the game; only the opening movie will play muted.
- **Changing the folder on desktop**: Launch with `--setup-original-audio` to reopen setup. The path is stored in `audio-sources.json` inside your [save directory](#save-data-locations), so changing it does not touch your saves.
- **Upgrading from an older build**: If an earlier build only cached audio, re-select the full original game root after upgrading.

</details>

---

## Reading and Gallery

Select **New Game** to begin the School Arc from the snowy prologue, or choose **Extras → After Story** to jump straight into After Story. Use **Load** to resume manual or quick saves.

| Menu | What You Can Do |
| :--- | :--- |
| **Config → Text & Font** | Switch between Simplified Chinese, Japanese, and bilingual mode, with separate font sizes for each language. [Settings Reference](docs/settings.md) |
| **Config → System → Gamepad** | Navigate with D-pad / left stick, scroll with right stick, remap buttons, adjust deadzones and scroll speed, and switch seamlessly back to mouse/keyboard. |
| **Reader Toolbar → History** | Review past lines, replay any line's original voice clip, or resume reading from an earlier line. |
| **Timeline** | Open from the title screen to browse all 6,700 scenes and 310 choices; click for details, double-click to play from that node. |
| **Extras** | Music Room, CG Gallery, Local Achievements, Legacy Save Import / Backup Manager, Credits, and *Tomoyo After*. |

<details>
<summary><strong>Controls &amp; Keyboard Shortcuts</strong></summary>

| Action | Default Desktop Control |
| :--- | :--- |
| Complete line / Advance | Left Click / `Enter` |
| Select choice | `↑` / `↓` + `Enter`, or Click |
| Step back one line | `←` / `Backspace` |
| Quick Save / Quick Load | `F5` / `F9` |
| Open menu / Go back | Right Click / `Esc` |
| Hide / Show dialogue box | `H` / `Space` |
| Toggle fullscreen | `F11` |

> On Android / iPad, tap to advance, tap choices directly, and use system back or edge gestures to return. On the Timeline, drag with one finger to pan and pinch with two fingers to zoom.

</details>

### Save Data Locations

Desktop builds automatically write a quick save when returning to the title screen or closing the window during normal reading. Before switching devices, export a backup via **Save Manager** or back up your save directory:

| Platform | Save Path |
| :--- | :--- |
| **Linux** | `~/.local/share/clannad-remake/saves` (or `$XDG_DATA_HOME/clannad-remake/saves` if `XDG_DATA_HOME` is set) |
| **Windows** | `%LOCALAPPDATA%\springhill\clannad-remake\data\saves` |
| **macOS** | `~/Library/Application Support/org.springhill.clannad-remake/saves` |
| **Android** | App private storage (preserved when updating with the same signing key, or export/import ZIP via **Extras → Save Manager**) |
| **iPad** | `On My iPad / CLANNAD / saves` in the **Files** app |
| **Switch** | `switch/clannad-remake/saves/` on the SD card (NRO), or console user save data (NSP) |

---

## Artwork and HD Packs

Switch anytime under **Config → Display → Game Artwork** (also accessible mid-reading from the bottom toolbar; both modes share saves and resume from the current line):

- **Redrawn (Default)**: Uses the remake's backgrounds, character sprites, and event CGs (standard resolution bundled).
- **Original**: Reads original artwork directly from `g00` in your original game directory, displaying 4:3 frames centered cleanly inside the 16:9 UI.

### HD Artwork Expansion Packs

HD packs apply to **Redrawn** mode only. **Every ZIP part works independently**, so you can download only what you want or grab a complete set (also downloadable directly inside the game via **Check for Updates → HD Art Packs**):

| Tier | Parts | Total Size | Download |
| :--- | :---: | :---: | :--- |
| **2× HD Art Pack** | 3 ZIPs | ~5.72 GB | [GitHub Release][hd-2x] · [Website Magnet / Torrent][site] |
| **4× HD Art Pack** | 10 ZIPs | ~19.37 GB | [GitHub Release][hd-4x] · [Website Magnet / Torrent][site] |

Open **Config → Display** and click the current quality label next to **Artwork Quality** to import HD packs, fill in missing images, or revert to standard quality (missing HD entries fall back gracefully to standard art):

- **Windows / Linux / macOS**: Select multiple ZIPs at once; the game verifies, extracts, and enables them (original ZIPs can be deleted afterward). Compatible 2× and 4× packs can be mixed, preferring 4× when both exist.
- **macOS Direct-Read Mode**: Also supports reading 4× ZIPs directly without extraction (keep the original ZIP files in place).
- **Android**: Select all ZIPs of the same tier and version together; the app reads directly from the archives (keep the ZIP files).
- **iPad / Switch**: Manually place the HD pack and restart the game to reveal the quality option.

<details>
<summary><strong>Manual HD Pack Installation on Desktop</strong></summary>

Extract each ZIP and merge into the corresponding `assets/` folder (create it if missing):

| Run Mode | Target Path |
| :--- | :--- |
| Windows / Linux release package | `assets/` next to the executable |
| Running from source | `assets/` in the repository root |
| macOS `.app` | `~/Library/Application Support/org.springhill.clannad-remake/assets/` |

Verify `assets/art-upscaled/2x/manifest.json` or `assets/art-upscaled/4x/manifest.json` exists, then restart and select HD in **Display → Artwork Quality**.

</details>

---

## Expansions and Updates

### Expansion: *Tomoyo After*

- **Prerequisite**: You must complete **Tomoyo's story in the main game** first before entering **Extras → Tomoyo After**.
- **Installation**: Install directly in-game via **Config → System → Check for Updates → Expansions**, or download the [full expansion ZIP][expansion-tomoyo-after] and import it offline from the same screen.
- **Original Files Required**: On first entry, select your *Tomoyo After* RealLive installation directory containing `SEEN.TXT` (both Chinese and original Japanese editions are supported).
- **Full Isolation**: Saves, timeline, music room, and CG gallery for *Tomoyo After* are stored separately from the main story; uninstalling the expansion keeps all player saves intact.

### Unified Online Update System

Open **Config → System → Check for Updates** to manage everything in one place:

1. **Game Updates**: Verifies Ed25519-signed manifests, downloads via **P2P / HTTPS** with SHA-256 verification, and on desktop performs automatic replacement with startup health checks and rollback on failure.
2. **Content Hot-Updates**: Delivers incremental script, direction, and artwork patches. Before activating story updates at the title screen, all existing player saves are dry-run verified to guarantee compatibility.
3. **HD Packs & Expansions**: Supports resumable downloads, skipping already-installed HD parts, and P2P seeding acceleration.

> Architecture and signed manifest specifications are documented in [UPDATE_SYSTEM.md](UPDATE_SYSTEM.md).

---

## Visual & System Design

<div align="center">
  <img src="assets/art/title-v1/STT_BG10.png" width="760" alt="Title Screen">
  <br>
  <sub><em>Each Light Orb collected along your journey illuminates beneath the tree on the title screen.</em></sub>
</div>

<br>

- **Dialogue & Original Voices**: Bilingual Chinese and Japanese lines appear stacked in one dialogue box—place your preferred language on the bottom as primary text and tune each font size independently. Open History anytime to replay the original voice line.
- **Branches & Rewinding**: When multiple routes converge into the same scene, the Timeline renders one shared node while remembering every incoming path. Jump back to try another choice without losing sight of routes already explored.
- **Title Screen & Collections**: Collected Light Orbs light up one by one beneath the title-screen tree; the Music Room can filter to tracks you have heard, and the CG Gallery tracks individual scene variations you have unlocked.

---

## Building from Source

Switch to the branch for your target platform before building (or shallow-clone a single branch, e.g. `git clone --depth 1 --branch windows_platform https://github.com/MuRongxin/CLANNAD-remake.git`):

> Platform Branches: [Linux (`main`)][linux] · [Windows (`windows_platform`)][windows] · [Android (`android_platform`)][android] · [macOS (`macos_platform`)][macos] · [iPad (`ios_platform`)][ios] · [Switch (`switch_platform`)][switch]

**Common Prerequisites**: Rust `1.94+`, Node.js `18+` (for timeline generation), Python `3.11+`, and FFmpeg (with `ffprobe` and `libvorbis` for build-time ending preparation). Desktop targets also require CMake to build SDL3. Source builds still require an original game directory at runtime.

<details>
<summary><strong>Linux</strong> · x86_64</summary>

On Ubuntu / Debian, install `libasound2-dev`, `libxkbcommon-dev`, `libwayland-dev`, `libegl-dev`, and `libudev-dev`.

```bash
git switch main
bash tools/build.sh build --locked
./launch.sh
```

Pass `--original-audio "/path/to/CLANNAD"` to specify the original directory, `--wayland` or `--x11` to choose the window backend, `--timeline` to open the timeline directly, or `--verify-tv-ending` to self-check 1080p ending streaming. Package a local debug build with `python3 tools/package.py --profile debug`.

</details>

<details>
<summary><strong>Windows</strong> · x64</summary>

Install the Rust x64 MSVC toolchain, Visual Studio "Desktop development with C++", and the Windows SDK, then run in PowerShell:

```powershell
git switch windows_platform
cargo run --locked --bin clannad-remake
```

To package a build, run `bash packaging/windows/build-audio-helper.sh` inside MSYS2 MINGW64 (with GCC, make, curl, tar, and xz), then return to PowerShell:

```powershell
cargo run --locked --bin clannad-remake -- --verify-resources
python tools/package.py --profile debug --target x86_64-pc-windows-msvc
```

See [Windows Signing Notes][windows-signing] for signing details.

</details>

<details>
<summary><strong>Android</strong> · ARM64</summary>

On x86_64 Linux, install JDK 17, Android SDK Platform 35, Build Tools 35.0.0, NDK r27+, `cwebp`, and Python Pillow (defaults to `~/android-sdk`, or override via `ANDROID_HOME` and `ANDROID_NDK_HOME`):

```bash
git switch android_platform
rustup target add aarch64-linux-android
python3 packaging/android/build.py --debug-key
```

The [build script][android-build] prints the output APK path, which can be installed via `adb install -r "<apk>"`. Debug and release signatures cannot install over each other; use `--release-key` with `--signing-config` for release signing.

</details>

<details>
<summary><strong>macOS</strong> · Apple Silicon</summary>

Install Xcode Command Line Tools, Homebrew, and native ARM64 Python. Follow the [macOS Build Guide][macos-guide] to verify dependencies and FFmpeg:

```bash
git switch macos_platform
cargo build --locked --bin clannad-remake
python3 tools/package.py --profile debug
```

The [packaging script][macos-package] writes the ZIP and `CLANNAD.app` bundle to `dist/`.

</details>

<details>
<summary><strong>iPad</strong> · ARM64</summary>

Run on an Apple Silicon Mac with Xcode installed:

```bash
git switch ios_platform
rustup target add aarch64-apple-ios
python3 packaging/ios/build.py
```

Take the matching unsigned IPA and `standard.pak` from `dist/` and follow the iPad instructions under [First Launch](#first-launch).

</details>

<details>
<summary><strong>Nintendo Switch</strong> · Experimental Port</summary>

Not yet verified on retail hardware—read the [Switch Guide][switch-guide] first. Unpack `nsp-kit` on your computer with Python 3, Git, and FFmpeg available, then run inside the kit directory:

```bash
bash make-data.sh
python3 prepare-original.py "/path/to/CLANNAD" original
```

NRO and slim NSP use sibling `data/` and `original/` folders under `switch/clannad-remake/` on the SD card; full NSP bundles remake data and only needs `original/`.

</details>

---

## Contributing & Disclaimer

Thank you to everyone seeding torrents, sharing builds, and reporting feedback. Contributions via Issues and Pull Requests are welcome—see [CONTRIBUTING.md](CONTRIBUTING.md).

> [!NOTE]
> This is an independent, non-commercial fan project unaffiliated with the original creators or publishers. All rights to the original *CLANNAD* visual novel and TV anime—including characters, artwork, text, music, voices, video, and trademarks—belong to their respective copyright holders. **Please support the official release of *CLANNAD*.**

[site]: https://clannadre.pages.dev
[game-release]: https://github.com/MuRongxin/CLANNAD-remake/releases
[hd-2x]: https://github.com/MuRongxin/CLANNAD-remake/releases/tag/art-2x-20261223
[hd-4x]: https://github.com/MuRongxin/CLANNAD-remake/releases/tag/art-4x-20261223
[expansion-tomoyo-after]: https://github.com/MuRongxin/CLANNAD-remake/releases/tag/expansion-tomoyo-after-r1
[linux]: https://github.com/MuRongxin/CLANNAD-remake/tree/main
[windows]: https://github.com/MuRongxin/CLANNAD-remake/tree/windows_platform
[android]: https://github.com/MuRongxin/CLANNAD-remake/tree/android_platform
[macos]: https://github.com/MuRongxin/CLANNAD-remake/tree/macos_platform
[ios]: https://github.com/MuRongxin/CLANNAD-remake/tree/ios_platform
[switch]: https://github.com/MuRongxin/CLANNAD-remake/tree/switch_platform
[windows-guide]: https://github.com/MuRongxin/CLANNAD-remake/blob/windows_platform/docs/windows.md
[windows-signing]: https://github.com/MuRongxin/CLANNAD-remake/blob/windows_platform/docs/windows-signing.md
[android-build]: https://github.com/MuRongxin/CLANNAD-remake/blob/android_platform/packaging/android/build.py
[macos-package]: https://github.com/MuRongxin/CLANNAD-remake/blob/macos_platform/tools/package.py
[macos-guide]: https://github.com/MuRongxin/CLANNAD-remake/blob/macos_platform/packaging/macos/README.md
[switch-guide]: https://github.com/MuRongxin/CLANNAD-remake/blob/switch_platform/switch/README.md
