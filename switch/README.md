# CLANNAD Remake · Nintendo Switch 移植（Atmosphère 自制软件）

这是 `switch_platform` 分支：把本项目移植到装有 [Atmosphère](https://github.com/Atmosphere-NX/Atmosphere) 的 Nintendo Switch 上，以自制软件（`.nro`）运行，并可以在本地打包成可安装的 `.nsp`。

> **当前阶段：里程碑 1。** 目标是能编译出 `.nro`，并在真机上进入标题画面、播放序章文字与语音。**这些都还没有在真机上验证过**，见下方“状态”。

桌面版不受影响：所有 Switch 代码都在 `cfg(target_os = "horizon")` 之后，`switch/` 目录只在运行这里的脚本时才会用到。

## 状态

| 项目 | 状态 |
|---|---|
| 编译 `.nro`（GitHub Actions） | 由 `.github/workflows/switch.yml` 在 devkitA64 容器中构建 |
| 渲染 | wgpu GLES 后端 + devkitPro 的 switch-mesa（EGL），固定 1280×720 帧缓冲（底座模式由系统放大到电视）。**未在真机验证** |
| 资源 | 不再嵌入程序：按需从 NSP 的 RomFS（`romfs:/`）或 SD 卡 `sdmc:/switch/clannad-remake/data/` 读取 |
| 音频 | rodio 混音 → libnx audout（48 kHz 立体声）。**未在真机验证** |
| 手柄 | 见下方按键表。**未在真机验证** |
| 触屏 | 触屏当作鼠标左键（点按 = 点击/推进）。暂无安卓版的手势 |
| 存档 | `sdmc:/switch/clannad-remake/saves/` |
| HD 美术包 | 可选：放在 `sdmc:/switch/clannad-remake/assets/art-upscaled/4x/`（未验证） |
| 已知限制 | 真结局片尾（TV ending）画面在 Switch 上暂为空白；语音/音乐读入后常驻内存（一次游戏会话内逐渐增长）；1080p 底座渲染未做 |

## 按键

| 操作 | 按键 |
|---|---|
| 推进对话 / 确认 | A |
| 菜单 / 返回 | B 或 + |
| 选择选项 | 十字键 / 左摇杆（按住会连发） |
| 回看上一句 | L 或 ZL |
| 按住快进 | R 或 ZR |
| 隐藏对话框 | X |
| 对话历史 | Y |
| 快速存档 | − |
| 点击 | 触屏 |

## 构建

### 方式一：GitHub Actions（推荐）

推送到 `switch_platform` 分支（或在 Actions 页手动运行 “Nintendo Switch homebrew”）后，工作流会在 `devkitpro/devkita64` 容器里构建，并上传产物 `clannad-remake-switch-nro`：

- `clannad-remake.nro`：程序本体（不含大部分游戏资源）
- `assets.txt`：资源槽位清单（与这一版程序一一对应）

### 方式二：本地（Linux）

需要：

- [devkitPro](https://devkitpro.org/wiki/Getting_Started)：`devkitA64`、`libnx`、`switch-tools`、`switch-mesa`、`switch-libdrm_nouveau`
- Rust nightly（脚本固定为 `nightly-2026-10-26`，带 `rust-src`）：`rustup toolchain install nightly-2026-10-26 --component rust-src`
- Node.js 18+、Python 3、FFmpeg（`build.rs` 要生成时间线布局和片尾影片）
- 完整的 `assets/` 目录（`build.rs` 会给每个资源编号；体积很大）

然后在仓库根目录：

```bash
switch/scripts/build.sh          # → switch/build/clannad-remake.nro
switch/scripts/make-romfs.sh     # → switch/build/romfs/（standard.idx、standard-N.bin、text/）
```

`make-romfs.sh` 把所有资源按 `build.rs` 分配的顺序打包成若干个不超过 512 MiB 的 bank（FAT32 的 SD 卡也能放下），再加上启动时解析的大型剧本 JSON。

## 运行 `.nro`

1. 把 `switch/build/romfs/` 里的**全部内容**复制到 SD 卡 `sdmc:/switch/clannad-remake/data/`。
2. 把 `clannad-remake.nro` 复制到 `sdmc:/switch/`。
3. **务必用“标题接管”方式启动**（按住 R 打开任意游戏进入 hbmenu），不要从相册小程序启动：相册模式只有约 400 MB 内存，不够用。
4. 程序与 `data/` 必须来自同一次构建（`standard.idx` 的槽位数要和程序一致，否则会报错提示重新打包）。

崩溃信息写在 `sdmc:/switch/clannad-remake/fatal.txt` 和 `stderr.txt`。

## 本地制作 NSP（使用你自己的密钥）

1. 用 [Lockpick_RCM](https://github.com/shchmue/Lockpick_RCM) 从**你自己的主机**导出 `prod.keys`。
2. 准备 [hacBrewPack](https://github.com/rlaphoenix/hacBrewPack)。
3. 运行：

```bash
switch/scripts/make-nsp.sh ~/switch/prod.keys                    # 默认把 switch/build/romfs 打进 NSP
switch/scripts/make-nsp.sh ~/switch/prod.keys switch/build/romfs /path/to/hacbrewpack
```

输出 `switch/build/CLANNAD.nsp`（标题 ID `01004C414E4E0000`，位于自制软件范围）。不带 RomFS 时，NSP 会改为读取 `sdmc:/switch/clannad-remake/data/`。

**`prod.keys` 绝不能提交到仓库或分享给任何人。** 脚本只在本地读取它，CI 永远不会用到它。

## 用 DBI 安装

1. 在 Switch 上打开 [DBI](https://github.com/rashevskyv/dbi)。
2. 通过 USB（“Run MTP responder” 或 DBIbackend）或直接从 SD 卡选择 `CLANNAD.nsp` 安装。含 RomFS 的 NSP 超过 4 GB，用 MTP / USB 安装更方便。
3. 安装完成后从 HOME 菜单启动“CLANNAD”。

## 风险提示

- 安装 NSP 属于修改主机系统内容。建议**只在 emuMMC（虚拟系统）中使用**，并用 [90DNS](https://gitlab.com/a/90dns) 或同类方式屏蔽任天堂服务器，降低被封禁（ban）的风险。在联网的真实系统（sysMMC）上安装自制 NSP 有被封的可能，后果自负。
- 本项目与任天堂、Key / Visual Arts 无关。

## 版权

- **不要分发包含 CLANNAD 原版资源的 NSP 或 RomFS/data 文件夹。** 它们只能用于你自己的主机。
- 本目录的移植代码改编自：
  - [MakrSas/horizon-switch](https://github.com/MakrSas/horizon-switch)（MIT，见 `switch/LICENSE.horizon-switch`）：自定义目标 `aarch64-nintendo-switch-newlib.json`、`std/std.patch`、`nxshim`、构建与打包脚本，以及 `patches/` 中 libc、getrandom、winit（`platform_impl/nx`）、wgpu / wgpu-core / wgpu-hal（switch-mesa EGL 上的 GLES）的补丁。
  - 本仓库 `android_platform` 分支：按需读取资源的 bank 格式，以及 glyphon 的 GLES 着色器修复（`patches/glyphon.patch`）。
  - 被打补丁的 crate 保留各自的许可证（libc、getrandom、memmap2、winit、wgpu、glyphon：MIT 或 Apache-2.0；glyphon 另含 Zlib）。补丁在构建时由 `switch/scripts/prepare-crates.sh` 应用到 crates.io 上与 `Cargo.lock` 完全一致的版本（会校验 SHA-256）。

## 工作原理（简述）

- **目标平台**：`target_os = "horizon"`，用 `-Z build-std` 从打过补丁的 `rust-src` 构建 std，由 devkitA64 的 gcc 链接 libnx、switch-mesa（`-lEGL -lglapi -ldrm_nouveau`）和 `nxshim`。
- **资源**（`src/asset_data.rs`）：在 Switch 上 `build.rs` 不嵌入任何大文件，而是给每个资源一个槽位号；运行时从 `standard.idx` 查到 bank 与偏移再读取。贴图读完即解码、释放；语音和音乐读入后常驻。
- **音频**（`src/audio/horizon.rs`）：rodio 只做解码与混音，独立线程把混音结果转成 16 位 PCM 交给 audout。
- **输入**（`src/switch.rs` + `src/main.rs`）：手柄按键映射到桌面版已有的键盘快捷键；触屏由打过补丁的 winit 作为鼠标事件送出。

## 下一步

1. 真机验证：启动、标题画面、序章文字与语音、存读档。
2. 让音频/大资源改用可释放的引用计数缓冲，取代常驻缓存。
3. 底座 1920×1080 渲染、性能调优（纹理上传预算、CPU 频率）。
4. 把 TV ending 改为按需读取，补上真结局片尾。
5. 安卓版的触屏手势（`src/touch.rs`）移植。
