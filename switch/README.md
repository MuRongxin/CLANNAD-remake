# CLANNAD Remake · Nintendo Switch 移植（Atmosphère 自制软件）

这是 `switch_platform` 分支：把本项目移植到装有 [Atmosphère](https://github.com/Atmosphere-NX/Atmosphere) 的 Nintendo Switch。**主要产物是可安装的独立 `.nsp`**（程序 + 全部标准资源都在 NSP 的 RomFS 里，不是转发器）；`.nro` 仍可用于调试。

> **状态：能在 GitHub Actions 中编译、打包；尚未在真机上验证。** 下面标“未验证”的部分都还没有在 Switch 上跑过。

桌面版不受影响：Switch 代码都在 `cfg(target_os = "horizon")` 之后（手柄映射 `src/gamepad.rs` 是纯 Rust，桌面上只用于单元测试）。

## 状态

| 项目 | 状态 |
|---|---|
| 编译（GitHub Actions） | `.github/workflows/switch.yml`，devkitA64 容器；产物 `nsp-kit`（主要）与 `clannad-remake-switch-nro` |
| 渲染 | wgpu GLES + devkitPro switch-mesa（EGL），1280×720；底座模式可选 1920×1080（下次启动生效）。**未验证** |
| 资源 | NSP：RomFS（`romfs:/`）；`.nro`：SD 卡 `sdmc:/switch/clannad-remake/data/` |
| 音频 | rodio 混音 → libnx audout；按 HOME / 休眠时暂停供音线程。**未验证** |
| 手柄 | 可重新绑定，见下表与“按键设置”。**未验证** |
| 触屏 | 当作鼠标左键（点按 = 点击/推进） |
| 存档 | 安装为 NSP 时使用主机存档（随用户账号）；`.nro` 用 SD 卡。**未验证** |
| 已知限制 | 真结局片尾（TV ending）画面暂为空白；语音/音乐读入后常驻内存；按键提示图标目前只出现在按键设置界面，游戏内其他界面仍是键盘文字 |

## 按键

默认（“标准”预设、任天堂布局）：

| 操作 | 按键 | 方式 |
|---|---|---|
| 推进对话 / 确认 | A | 按下 |
| 返回 / 取消（阅读时打开菜单） | B | 按下 |
| 菜单 | + | 按下 |
| 按住快进 | R 或 ZR | 按住 |
| 自动模式开关 | Y | 按下 |
| 对话记录（再按关闭） | L | 按下 |
| 回退一句 | ZL | 按下 |
| 隐藏对话框 | X | 按下 |
| 快速存档 | −（短按） | 松开时触发 |
| 打开按键设置 | −（长按约 0.8 秒） | 长按 |
| 上下左右 / 选择选项 | 十字键或左摇杆（带死区，按住连发） | 连发 |
| 滚动对话记录、菜单列表 | 右摇杆 | 连续 |
| **紧急恢复默认按键** | **+ 和 − 同时按住 3 秒** | 固定，不能改 |
| 点击 | 触屏 | |

其他预设：

- **左手**：肩键左右互换（R 对话记录、ZR 回退、L/ZL 快进）。
- **单 Joy-Con（横握）**：一只 Joy-Con 横着拿时，四个按键按位置重新排列（右侧那颗是 A），SL = L（对话记录）、SR = R（快进），摇杆按下 = 菜单。选这个预设后，单只 Joy-Con 会被当作独立手柄。

“确认键位置”可切换为 **Xbox 布局**：A 与 B 在所有绑定中互换（下方的 B 确认、右侧的 A 返回）。

阅读时（故事画面）十字键左右不做事（避免误回退）；在菜单里左右用于翻页和调整。

## 按键设置（长按 −）

长按 − 打开按键设置。界面里的按键固定为：十字键 / 左摇杆上下选择，**A** 修改，左右调整选项，**X** 清除绑定，**B** 或 **+** 关闭并保存。

- 选中一个动作按 A，然后在 5 秒内按下想用的按键。
- 如果这个键已被其他动作使用，会提示冲突：**A** 替换（从原动作上移除该键），**B** 取消。
- “确认”和“返回”必须始终有按键，不能被清除或抢走。
- 同一个键可以同时承担“短按”和“长按”两个动作（默认的 −），不算冲突。
- 选项：预设、确认键位置（任天堂/Xbox）、摇杆死区、选项出现时震动（HD 振动）、主机模式 1080p。
- 设置保存在存档目录的 `controller.json`，旧版本自动备份为 `controller.json.bak`；文件损坏时先用备份，再不行就恢复默认，并给出提示。
- 绑定乱了怎么办：**同时按住 + 和 − 3 秒**，恢复默认并保存。

`controller.json` 示例（按键名：`A B X Y L R ZL ZR Plus Minus DUp DDown DLeft DRight LStick RStick SL SR NavUp NavDown NavLeft NavRight`，`Nav*` 是左摇杆方向）：

```json
{
  "format": "clannad-remake/controller",
  "version": 1,
  "preset": "default",
  "layout": "nintendo",
  "bindings": { "confirm": ["A"], "back": ["B"], "fast_forward": ["R", "ZR"], "...": [] },
  "deadzone": 0.2,
  "repeat_delay_ms": 400,
  "repeat_interval_ms": 110,
  "scroll_speed": 12.0,
  "rumble": true,
  "docked_1080p": false
}
```

按键图标使用主机自带的 NintendoExt 共享字体（`plGetSharedFontByType`），所以显示的是系统里的按钮符号。

## 存档与账号

- **安装为 NSP 时**：启动时系统会要求选择用户（NACP 设为“需要账号”）。存档写进该用户的**主机存档数据**（标题 ID `01004C414E4E0000`），因此：
  - 在“系统设置 → 数据管理 → 管理存档数据”里能看到、删除；
  - 可以用 [JKSV](https://github.com/J-D-K/JKSV) 或 [Checkpoint](https://github.com/BernardoGiordano/Checkpoint) 备份/还原；
  - 每次写入（存档、设置、CG/音乐/成就记录、按键设置）后立即提交（commit），另外每 20 秒、按 HOME/休眠、退出时也会提交。空间不足时自动扩容（起始 64 MiB，上限 1 GiB）。
  - 第一次以 NSP 启动、主机存档为空时，会自动导入 `.nro` 在 SD 卡上的旧存档。
  - 主机存档打不开时（极少见），本次改用 SD 卡存档并提示。
- **`.nro`**：存档在 `sdmc:/switch/clannad-remake/saves/`。
- 崩溃信息始终写在 SD 卡 `sdmc:/switch/clannad-remake/fatal.txt` 和 `stderr.txt`。

## 制作 NSP（推荐：用 CI 的 nsp-kit）

CI 不接触任何主机密钥，也不上传原作资源。它产出一个小巧的 **`nsp-kit`**：已编译的程序（`exefs/main`、`main.npdm`）、`control/`（NACP 和各语言图标）、打包 RomFS 所需的清单与脚本、以及从源码编译的 `hacbrewpack`（Linux x86-64 静态程序）。最终 NSP 在**你自己的电脑上**用**你自己的密钥**生成：

1. 用 [Lockpick_RCM](https://github.com/shchmue/Lockpick_RCM) 从**你自己的主机**导出 `prod.keys`（通常在 SD 卡 `switch/prod.keys`）。
2. 打开仓库的 Actions → “Nintendo Switch homebrew” 最新成功的运行，下载产物 **`nsp-kit`** 并解压。
3. 在 Linux 或 Windows 的 WSL 中（需要 `git`、`python3`，约 15 GB 空间）：

```bash
cd nsp-kit
chmod +x make-nsp.sh hacbrewpack
./make-nsp.sh /path/to/prod.keys
```

脚本会：按 `romfs-src/COMMIT` 只稀疏下载需要的素材（约 5.5 GB）→ 打包完整 RomFS → 用 hacbrewpack 生成 **`nsp-kit/CLANNAD.nsp`**（约 5 GB，独立运行，不需要 SD 卡上的 data 文件夹）。

- 已经有同一提交的完整仓库时，可跳过下载：`./make-nsp.sh /path/to/prod.keys /path/to/CLANNAD-remake-Switch`
- 想用自己编译的 hacbrewpack：`HACBREWPACK=/path/to/hacbrewpack ./make-nsp.sh ...`
- macOS 请自行编译 [hacBrewPack](https://github.com/rlaphoenix/hacBrewPack) 后用 `HACBREWPACK=` 指定。

**`prod.keys` 绝不能提交到仓库或分享给任何人。** 它只在你本地被 hacbrewpack 读取。

## 安装 NSP

1. 在 Switch 上打开 [DBI](https://github.com/rashevskyv/dbi)（或 Tinfoil、Awoo Installer 等同类安装器）。
2. 推荐通过 USB 安装（DBI 的 “Run MTP responder” 或 DBIbackend），因为 NSP 超过 4 GB，FAT32 的 SD 卡放不下单个文件。
3. 装到 SD 卡（空间约 5 GB），完成后从 HOME 菜单启动“CLANNAD 重制版”。
4. 更新：用新 kit 重新生成 NSP，直接覆盖安装即可，主机存档会保留。

## 风险提示

- 安装自制 NSP 属于修改主机内容。建议**只在 emuMMC（虚拟系统）中使用**，并用 [90DNS](https://gitlab.com/a/90dns) 或 Atmosphère 的 DNS MITM 屏蔽任天堂服务器，降低被封禁（ban）的风险。在联网的真实系统（sysMMC）上安装有被封的可能，后果自负。
- 本项目与任天堂、Key / Visual Arts 无关。

## 版权

- **不要分发包含 CLANNAD 原版资源的 NSP、RomFS 或 data 文件夹。** 它们只能用于你自己的主机。
- 移植代码改编自：
  - [MakrSas/horizon-switch](https://github.com/MakrSas/horizon-switch)（MIT，见 `switch/LICENSE.horizon-switch`）：自定义目标、`std/std.patch`、`nxshim`、构建脚本，以及 `patches/` 中 libc、getrandom、winit、wgpu 系列的补丁。
  - [nixentric/rpynx](https://github.com/nixentric/rpynx)（MIT）：手柄映射的设计（动作→按键位掩码、按下/按住/连发、预设、冲突检测、必需动作、+/− 紧急恢复、带备份的 controller.json）。
  - Otorhin 的 Renpy2Switch：主机存档的挂载、创建、提交与扩容流程。
  - 本仓库 `android_platform` 分支：资源 bank 格式与 glyphon 的 GLES 修复。
  - NSP 打包使用 [hacBrewPack](https://github.com/rlaphoenix/hacBrewPack)（GPL-2.0，CI 从源码编译，单独放在 kit 里，不链接进游戏）。

## 运行 `.nro`（调试用）

1. Actions 产物 `clannad-remake-switch-nro` 里有 `clannad-remake.nro` 与 `assets.txt`。资源需本地打包：在完整仓库里运行 `switch/scripts/build.sh` 后 `switch/scripts/make-romfs.sh`，把 `switch/build/romfs/` 的**全部内容**复制到 `sdmc:/switch/clannad-remake/data/`。
2. 把 `.nro` 放到 `sdmc:/switch/`，**用“标题接管”方式启动**（按住 R 打开任意游戏进入 hbmenu），不要从相册启动（内存不够）。
3. 程序与 data 必须来自同一次构建。

## 本地构建（Linux）

需要 devkitPro（`devkitA64`、`libnx`、`switch-tools`、`switch-mesa`、`switch-libdrm_nouveau`）、Rust `nightly-2026-10-26`（带 `rust-src`）、Node.js 18+、Python 3、FFmpeg、完整的 `assets/`：

```bash
switch/scripts/build.sh                          # → switch/build/clannad-remake.nro / .elf
switch/scripts/make-nsp.sh /path/to/prod.keys    # → switch/build/nsp-kit/CLANNAD.nsp（用本仓库的素材）
```

## 工作原理（简述）

- **目标平台**：`target_os = "horizon"`，`-Z build-std` 从打过补丁的 `rust-src` 构建 std，devkitA64 链接 libnx、switch-mesa 与 `nxshim`。
- **资源**（`src/asset_data.rs`）：每个资源一个槽位号，运行时从 `standard.idx` 查 bank 与偏移读取。
- **音频**（`src/audio/horizon.rs`）：rodio 混音，独立线程转 16 位 PCM 交给 audout；失去焦点时停止供音。
- **输入**（`src/gamepad.rs` → `src/switch_input.rs` → `src/ui/gamepad.rs`）：libnx 读取按键与摇杆，映射成游戏动作；菜单沿用键盘导航路径，阅读画面直接执行动作。
- **系统事件**（`switch/nxshim/nxshim.c`）：`SuspendHomeSleepNotify` + applet hook 报告焦点、休眠恢复、底座切换与退出请求。
- **存档**（`src/switch.rs`）：`envIsNso()` 时 `accountGetPreselectedUser` / `pselShowUserSelector` → `fsdevMountSaveData("save", …)`，失败则 `fsCreateSaveDataFileSystem` 后重试；写入后 `fsdevCommitDevice`，空间不足时 `fsExtendSaveDataFileSystem`。
- **NSP**：`switch/scripts/make_nacp.py`（NACP）、`npdmtool`（npdm）、`switch/scripts/make-nsp-kit.sh`（kit）、`switch/nsp-kit/make-nsp.sh`（本地一条命令）。
