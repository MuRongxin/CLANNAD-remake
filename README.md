<div align="center">

<img src="assets/branding/app-icon.png" width="112" height="112" alt="CLANNAD Remake">

# CLANNAD Remake

**学园篇 · After Story · 智代 After**　—　*从樱花坡道上的相遇开始*

<p>
  <strong>简体中文</strong>　|　<a href="README.en.md">English</a>
</p>

<p>
  <a href="https://clannadre.pages.dev">
    <img src="https://img.shields.io/badge/专题下载站-clannadre.pages.dev-E88CA5?style=flat-square&logo=cloudflarepages&logoColor=white" alt="专题下载站">
  </a>
  <a href="https://github.com/MuRongxin/CLANNAD-remake/releases">
    <img src="https://img.shields.io/github/v/release/MuRongxin/CLANNAD-remake?style=flat-square&label=Release&color=5B8DEF" alt="Latest Release">
  </a>
  <a href="#下载与安装">
    <img src="https://img.shields.io/badge/Platforms-Linux%20%7C%20Windows%20%7C%20Android%20%7C%20macOS%20%7C%20iPad%20%7C%20Switch-3B4252?style=flat-square" alt="Platforms">
  </a>
  <a href="#从源码构建">
    <img src="https://img.shields.io/badge/Built%20with-Rust%202024%20%C2%B7%20wgpu-CE422B?style=flat-square&logo=rust&logoColor=white" alt="Rust">
  </a>
  <a href="https://github.com/MuRongxin/CLANNAD-remake/releases/tag/expansion-tomoyo-after-r1">
    <img src="https://img.shields.io/badge/追加篇章-智代%20After-7C6FD6?style=flat-square" alt="智代 After">
  </a>
</p>

<p>
  <a href="#下载与安装">下载与安装</a>　·　
  <a href="#首次启动">首次启动</a>　·　
  <a href="#阅读与鉴赏">阅读与鉴赏</a>　·　
  <a href="#游戏美术与高清素材">游戏美术与高清素材</a>　·　
  <a href="#追加篇章与在线更新">追加篇章与更新</a>　·　
  <a href="#从源码构建">从源码构建</a>
</p>

<br>

<img src="assets/art/hill.png" width="840" alt="樱花坡道">

<sub><em>晨光穿过粉白的樱花，路面上的树影泛着蓝紫色。</em></sub>

</div>

<br>

> [!IMPORTANT]
> **CLANNAD Remake 不包含《CLANNAD》原作的任何游戏资源文件，必须配合正版原版游戏使用**（目前支持官方中文版）。
>
> 本项目是由玩家使用 **Rust** 重写剧情引擎与界面的非官方开源扩展，提供全套重绘美术、中日双语、全域剧情时间线、本地成就、统一签名更新以及独立追加篇章《智代 After》。

---

## 核心特性

<table>
  <tr>
    <td width="50%" valign="top">
      <strong>🎨 重绘 / 原版双画质实时切换</strong><br>
      内置全套 1,617 张 Q98 标准重绘美术，阅读中可随时切回原版 4:3 美术（共用存档）；另提供 2× / 4× 独立高清美术扩展包按需导入。
    </td>
    <td width="50%" valign="top">
      <strong>🗣️ 中日双语与原声回听</strong><br>
      支持简体中文、日文与中日双语上下同屏排布，可分别调整两种文字字号；在历史记录中点选任意台词即可重听原作配音或回溯阅读。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <strong>🗺️ 全域剧情时间线</strong><br>
      在一张图上纵览学园篇与 After Story 共 <strong>6,700 个场景</strong>与 <strong>310 处选择</strong>，自动记录汇合路径，单击看详情、双击从节点直接开玩。
    </td>
    <td width="50%" valign="top">
      <strong>🎬 无损 1080p 真结局片尾 · 单包直出</strong><br>
      真结局 TV 片尾采用零临时文件流式解码无损 1080p 原画，同时将 Linux / Windows / Android 发行包压入 2 GB 以内，告别分卷合并。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <strong>🌸 独立追加篇章《智代 After》</strong><br>
      通关本篇智代故事后于「特别收录」开启，独立存档、独立时间线与独立鉴赏进度，支持在线安装与增量更新。
    </td>
    <td width="50%" valign="top">
      <strong>🔄 签名热更新与 P2P 加速下载</strong><br>
      内置 Ed25519 签名清单校验、热更新前全量旧档兼容检测、异常自动回滚，以及 HTTPS / P2P 双通道统一下载器。
    </td>
  </tr>
</table>

---

## 下载与安装

推荐优先通过 **[专题下载站][site]** 获取（同时提供直链、磁力链接与 `.torrent` 种子文件），或前往 **[GitHub Releases][game-release]** 下载对应平台安装包。

- 常规最新发行版提供 **Linux、Windows 与 Android 单文件完整包**（直接可用，无需合并分卷）。
- **macOS 与 iPad** 请在 [历史发行版][game-release] 中选择最近一次包含对应平台安装包的版本。

| 平台 | 发行形态 | 安装与启动 |
| :--- | :--- | :--- |
| **Windows 10 / 11** (`x64`) | 单包 `.zip` | 完整解压 ZIP，保留配套文件，双击 `clannad-remake.exe`。[Windows 使用说明][windows-guide] |
| **Linux** (`x86_64`) | 单包 `.tar.gz` | 解压后在目录内运行 `./clannad-remake`。若无执行权限，运行 `chmod +x clannad-remake tools/ffmpeg`。[Linux 使用说明](packaging/linux/README.txt) |
| **Android 7.0+** (`ARM64`) | 单包 `.apk` | 传到手机后直接安装。后续更新使用相同签名的 APK 覆盖安装即可保留进度。 |
| **macOS** (`Apple Silicon`) | 历史版分卷（实验版） | 解压 `darwin-arm64.zip` 后在 Finder 打开 `CLANNAD.app`。此版本采用临时签名，未经 Apple 公证。 |
| **iPadOS 15+** (`ARM64`) | 历史版 IPA + 资源分卷 | 下载同一次构建的未签名 IPA 与全部 `ios-arm64-resources` 分卷，自行签名安装 IPA 并解压出 `standard.pak`。 |
| **Nintendo Switch**（实验性） | 离线构建 / SD 卡部署 | 尚未完成真机验证，请先阅读 [Switch 指南][switch-guide]。 |

> [!TIP]
> - **分卷解压**（仅历史版 macOS / iPad）：将**同一版本、同一平台的全部分卷**（`.7z.001`、`.7z.002`…）放在同一目录，用 7-Zip 打开第一卷 `.7z.001` 解压一次即可。
> - **文件校验**：`SHA256SUMS.txt` 用于校验直接下载的单包、APK、IPA 和分卷；`ORIGINAL-SHA256SUMS.txt` 用于校验解压后的完整游戏包和 iPad 的 `standard.pak`。

---

## 首次启动

> [!TIP]
> 如果通过 Steam 安装原版，在库中右键《CLANNAD》，选择 **「管理 → 浏览本地文件」**，打开的就是要指定的**原版游戏根目录**。请完整保留其中的 `dat`、`g00`、`mov`、`bgm`、`koe` 和 `wav` 文件夹。

- **Windows / Linux / macOS**：启动后在标题画面引导中点击「选择文件夹」指定原版目录，也可直接粘贴路径后点击「检查目录」。
- **Android**：先将电脑上的整个原版游戏文件夹复制到手机，再在 remake 中点击「选择文件夹」选中该目录并授权访问。
- **iPad**：在「文件」App 中将整个原版游戏文件夹放到「我的 iPad / CLANNAD」，并将同版 `standard.pak` 放在旁边（或在向导中导入）。若提示重启，请从后台关闭后重新打开。

核验通过后会自动进入游戏并记住原版位置（iPad 固定读取「我的 iPad / CLANNAD」）。默认直接只读访问原版目录；在引导中勾选**「游戏资源加速」**会在后台复制所需资源以提升加载速度（额外占用磁盘空间，但切换原版美术时仍需保留原版文件夹）。

<details>
<summary><strong>目录核验失败或需要更换原版位置？</strong></summary>

- **提示缺少资源**：请确认选中的是包含 `dat`、`g00` 等子目录的**上一级根目录**，而非某个子文件夹。
- **仅片头音轨解析失败**：仍可正常进入游戏，片头将静音播放。
- **桌面端更换原版目录**：启动时加上 `--setup-original-audio` 参数可重新打开引导。目录记录保存在[存档目录](#存档位置)的 `audio-sources.json` 中，更换位置不会影响已有存档。
- **旧版升级提示**：若旧版只缓存了音频，升级后请重新指定完整的原版根目录。

</details>

---

## 阅读与鉴赏

初次游玩选择 **New Game**，学园篇将从雪原序章开始；想直接进入后日谈，可选择 **Extras → After Story**。下次启动时从 **Load** 恢复手动或快速存档。

| 入口 | 功能说明 |
| :--- | :--- |
| **Config → 文本与字体** | 在简体中文、日文与中日双语之间切换，分别调整两种语言的字号。[文字与声音设置](docs/settings.md) |
| **Config → 系统 → 手柄** | 方向键 / 左摇杆导航、右摇杆滚动；支持自定义按键映射、摇杆死区与滚动速度，随时切回键鼠。 |
| **阅读工具条 → 历史** | 浏览已读台词，单击重听原作配音，或直接从任意一句继续阅读。 |
| **Timeline** | 从标题页打开剧情时间线，总览 6,700 个场景与 310 处选择；单击看详情，双击从该节点游玩。 |
| **Extras** | 收录音乐鉴赏、CG 鉴赏、本地成就、原版进度导入 / 存档备份管理、制作人员与《智代 After》入口。 |

<details>
<summary><strong>常用操作与快捷键</strong></summary>

| 操作 | 桌面默认按键 |
| :--- | :--- |
| 补全当前台词 / 推进下一句 | 单击 / `Enter` |
| 选择分支 | `↑` / `↓` + `Enter`，或直接单击选项 |
| 回退一句 | `←` / `Backspace` |
| 快速存档 / 快速读档 | `F5` / `F9` |
| 打开菜单 / 返回上一级 | 右键 / `Esc` |
| 隐藏 / 显示对话框 | `H` / `Space` |
| 切换全屏 | `F11` |

> 移动端（Android / iPad）可轻点画面推进台词、点选分支、系统返回键或边缘手势返回菜单；时间线支持单指拖动浏览、双指缩放。

</details>

### 存档位置

桌面版在正常阅读时返回标题或关闭窗口会自动写入快速存档。更换设备前，建议通过游戏内「存档管理」导出备份，或直接备份对应存档目录：

| 平台 | 存档路径 |
| :--- | :--- |
| **Linux** | `~/.local/share/clannad-remake/saves`（设置了 `XDG_DATA_HOME` 时为 `$XDG_DATA_HOME/clannad-remake/saves`） |
| **Windows** | `%LOCALAPPDATA%\springhill\clannad-remake\data\saves` |
| **macOS** | `~/Library/Application Support/org.springhill.clannad-remake/saves` |
| **Android** | 应用私有目录（使用同签名 APK 覆盖安装即可保留，亦可在「特别收录 → 存档管理」导入导出 ZIP） |
| **iPad** | 「文件」App 中的 `我的 iPad / CLANNAD / saves` |
| **Switch** | NRO 位于 SD 卡 `switch/clannad-remake/saves/`；NSP 使用主机用户存档 |

---

## 游戏美术与高清素材

在 **设置 → 显示与画面 → 游戏美术** 中可随时切换（阅读中也可通过底部工具条打开，两种模式共用存档，切换后从当前台词无缝继续）：

- **重绘（默认）**：使用 remake 的背景、立绘与事件 CG，标准清晰度随游戏内置。
- **原版**：直接从原版目录的 `g00` 读取原作画面；界面保持 16:9，4:3 原画居中完整显示，两侧留黑。

### 高清美术扩展包

高清美术包仅用于**「重绘」模式**。**每个分包 ZIP 都可独立生效**，可按需下载；完整安装选择以下任意一套即可（也可以直接在游戏内「检查更新 → 高清素材包」在线下载）：

| 规格 | 分包数量 | 总大小 | 获取方式 |
| :--- | :---: | :---: | :--- |
| **2× 高清美术扩展包** | 3 个 ZIP | 约 5.72 GB | [GitHub Release][hd-2x] · [专题站磁力/种子][site] |
| **4× 高清美术扩展包** | 10 个 ZIP | 约 19.37 GB | [GitHub Release][hd-4x] · [专题站磁力/种子][site] |

进入 **设置 → 显示与画面**，点击「素材清晰度」右侧当前画质即可导入、补全缺图或切回标准画质（缺图时自动回退标准图）：

- **Windows / Linux / macOS**：可一次多选 ZIP，游戏自动校验、解压并启用，导入完成后可删除原 ZIP；2× 与 4× 可混用，同图优先 4×。
- **macOS 直读模式**：另支持「直接读取 4× ZIP」，无需解压，需保留原 ZIP。
- **Android**：一次选择同倍率、同版本的全部 ZIP，游戏直接读取压缩包，请保留原 ZIP。
- **iPad / Switch**：需先手动放入高清包并重启游戏，识别后即显示清晰度选项。

<details>
<summary><strong>桌面端手动安装高清素材</strong></summary>

将各 ZIP 逐个解压并合并到对应 `assets/` 目录（目录不存在时可新建）：

| 运行方式 | 解压目标路径 |
| :--- | :--- |
| Windows / Linux 发行包 | 可执行文件同级的 `assets/` |
| 从源码运行 | 仓库根目录的 `assets/` |
| macOS `.app` | `~/Library/Application Support/org.springhill.clannad-remake/assets/` |

解压完成后应能看到 `assets/art-upscaled/2x/manifest.json` 或 `assets/art-upscaled/4x/manifest.json`，重启游戏即可在「显示与画面 → 素材清晰度」中启用。

</details>

---

## 追加篇章与在线更新

### 追加篇章：《智代 After》

- **解锁条件**：必须先结束本篇**智代故事**，之后才能从 **「特别收录 → 智代 After」** 进入。
- **安装方式**：在 **「环境设置 → 系统 → 检查更新 → 追加篇章」** 中一键在线下载安装，或提前下载 [完整扩展包 ZIP][expansion-tomoyo-after] 在同一页面选择离线安装。
- **原版资源**：首次进入时需要自备含 `SEEN.TXT` 的《智代 After》RealLive 原版安装目录（支持中文版与日文原版）。
- **独立隔离**：本篇与《智代 After》的存档、时间线、音乐室与图鉴进度完全独立保存，卸载扩展包时不会删除玩家存档。

### 统一在线更新系统

在 **「环境设置 → 系统 → 检查更新」** 中，可统一检查并下载：

1. **游戏程序更新**：自动拉取已签名的更新清单、通过 **P2P / HTTPS** 下载并校验 SHA-256，桌面端支持重启自动替换与启动健康自检（失败自动回滚到上一版本）。
2. **内容热更新**：支持剧本、演出与美术补丁增量生效；涉及剧情变更时会在返回标题页前对玩家全部已有存档做兼容性干跑校验，确保旧档安全。
3. **高清素材包与追加篇章**：支持断点续传、按需只下载缺失分包，以及 P2P 做种加速。

> 统一更新架构与签名校验细节详见 [UPDATE_SYSTEM.md](UPDATE_SYSTEM.md)。

---

## 画面与系统设计

<div align="center">
  <img src="assets/art/title-v1/STT_BG10.png" width="760" alt="标题画面">
  <br>
  <sub><em>故事里收集到的光玉，会在标题画面的树下逐颗亮起。</em></sub>
</div>

<br>

- **对白与原声**：中日双语对白上下排在同一个对话框内，你可以把更熟悉的语言放在下方作为主文本，独立微调字号；打开历史记录即可重听任意一句的原作配音。
- **分支与回溯**：两条路线汇入同一段剧情时，时间线上只绘制一个场景，却分别记录你从哪条路抵达这里；回到先前的选择尝试不同分支，原先走过的轨迹依然保留在图上。
- **标题与收藏**：旅途中收集的光玉会在标题画面的树下逐颗亮起；音乐室可按已听曲目筛选，CG 鉴赏也会细致记录同一场景中解锁过的不同差分。

---

## 从源码构建

请按目标平台切换对应分支后再执行构建命令（若只需单个平台，可直接浅克隆目标分支，例如 `git clone --depth 1 --branch windows_platform https://github.com/MuRongxin/CLANNAD-remake.git`）：

> 平台分支：[Linux (`main`)][linux] · [Windows (`windows_platform`)][windows] · [Android (`android_platform`)][android] · [macOS (`macos_platform`)][macos] · [iPad (`ios_platform`)][ios] · [Switch (`switch_platform`)][switch]

**通用构建依赖**：Rust `1.94+`、Node.js `18+`（生成时间线）、Python `3.11+` 与 FFmpeg（含 `ffprobe` 及 `libvorbis` 编码器，构建时处理片尾动画）；桌面端另需 CMake 编译 SDL3。源码构建运行同样需要配合原版游戏目录。

<details>
<summary><strong>Linux</strong> · x86_64</summary>

Ubuntu / Debian 需安装 `libasound2-dev`、`libxkbcommon-dev`、`libwayland-dev`、`libegl-dev` 和 `libudev-dev`。

```bash
git switch main
bash tools/build.sh build --locked
./launch.sh
```

可用 `./launch.sh --original-audio "/path/to/CLANNAD"` 指定原版目录；`--wayland` / `--x11` 用于指定窗口后端，`--timeline` 可直接打开时间线，`--verify-tv-ending` 可自检 1080p 片尾流式解码。打包本地开发版运行 `python3 tools/package.py --profile debug`。

</details>

<details>
<summary><strong>Windows</strong> · x64</summary>

安装 Rust x64 MSVC 工具链、Visual Studio「使用 C++ 的桌面开发」工作负载与 Windows SDK，在 PowerShell 中运行：

```powershell
git switch windows_platform
cargo run --locked --bin clannad-remake
```

如需打包，先在 MSYS2 MINGW64（含 GCC、make、curl、tar、xz）中执行 `bash packaging/windows/build-audio-helper.sh`，再回到 PowerShell 校验资源并打包：

```powershell
cargo run --locked --bin clannad-remake -- --verify-resources
python tools/package.py --profile debug --target x86_64-pc-windows-msvc
```

详见 [Windows 签名说明][windows-signing]。

</details>

<details>
<summary><strong>Android</strong> · ARM64</summary>

在 x86_64 Linux 上准备 JDK 17、Android SDK Platform 35、Build Tools 35.0.0、NDK r27+、`cwebp` 及 Python Pillow（默认 SDK 路径 `~/android-sdk`，也可通过 `ANDROID_HOME` 与 `ANDROID_NDK_HOME` 指定）：

```bash
git switch android_platform
rustup target add aarch64-linux-android
python3 packaging/android/build.py --debug-key
```

[构建脚本][android-build]会输出 APK 路径，可通过 `adb install -r "APK路径"` 安装。注意调试签名与发行签名不可直接覆盖安装；使用自有发行签名时改用 `--release-key` 并配合 `--signing-config`。

</details>

<details>
<summary><strong>macOS</strong> · Apple Silicon</summary>

准备 Xcode 命令行工具、Homebrew 与原生 ARM64 Python，参考 [macOS 构建指南][macos-guide] 确认依赖与 FFmpeg 可用：

```bash
git switch macos_platform
cargo build --locked --bin clannad-remake
python3 tools/package.py --profile debug
```

[打包脚本][macos-package]会将 ZIP 与包含 `CLANNAD.app` 的目录输出到 `dist/`。

</details>

<details>
<summary><strong>iPad</strong> · ARM64</summary>

在装有 Xcode 的 Apple Silicon Mac 上执行：

```bash
git switch ios_platform
rustup target add aarch64-apple-ios
python3 packaging/ios/build.py
```

从 `dist/` 取出同一次构建的未签名 IPA 与 `standard.pak`，按 [首次启动](#首次启动) 中的 iPad 说明导入安装。

</details>

<details>
<summary><strong>Nintendo Switch</strong> · 实验性移植</summary>

尚未完成真机验证，请先阅读 [Switch 指南][switch-guide]。在电脑上解开 `nsp-kit`，准备 Python 3、Git 与 FFmpeg，从工具包目录运行：

```bash
bash make-data.sh
python3 prepare-original.py "/path/to/CLANNAD" original
```

NRO 与精简 NSP 使用 SD 卡 `switch/clannad-remake/` 下并排的 `data/` 与 `original/`；完整 NSP 已内含 remake 数据，仍需准备 `original/`。

</details>

---

## 参与贡献与免责声明

感谢持续做种、测试反馈与分享游戏的每一位玩家。欢迎通过 Issue 或 Pull Request 参与改进，详见 [贡献指南](CONTRIBUTING.md)。

> [!NOTE]
> 本项目由玩家出于热爱独立制作，与原作开发商及发行方无任何隶属关系。原作及 TV 动画的角色、美术、文字、音乐、配音、影像与标识等权利均归各自权利人所有。**请支持正版《CLANNAD》。**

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
