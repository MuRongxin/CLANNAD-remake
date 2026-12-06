# NSP 构建说明与启动崩溃修复（真机实测）

本文记录在真机（Atmosphère）上把精简 NSP 从「启动即大气层崩溃」修到「正常启动」的定位过程与结论，补充 [`README.md`](README.md) 的「NSP 无法启动」一节。**结论均来自 canary 单变量隔离实测，机制解释单独标注为推断。**

## 结论先行

- **根因（实测确认）**：NACP 的 `video_capture` 字段（偏移 `0x3035`）= `2`（启用录像）会导致启动时大气层崩溃。设为 `0` 即正常。
- 其余 NACP 字段——启动选用户（`0x3025=1`）、账户存档（`0x3080` 64 MiB 等）——经实测**安全，可保留**。
- npdm（含 8 MiB 主线程栈）与 logo 段经实测**均不影响启动**。
- **最快可用配方**：`./make-nsp.sh --no-save /path/to/prod.keys`（minimal NACP，存档走 SD 卡）。
- **推荐上游修复**：`switch/scripts/make_nacp.py` 中 full 模式的 `put(0x3035, "<B", 2)` 改为 `0`（或删除该行，默认即 0）。这样默认构建保留账户存档又不崩溃。

## 先分清两种「启动失败」

| 症状 | 含义 | 排查方向 |
|---|---|---|
| HOME 菜单「无法启动软件。请在 HOME 菜单中再试一次」，**无错误码** | 主机拒绝加载 NSP | ldr ACID 签名补丁等，见 README「NSP 无法启动」 |
| **大气层崩溃画面** / 「软件发生错误关闭」 / `crash_reports` 有记录 | 程序已被加载，运行中崩溃 | 本文：NACP `video_capture` 等元数据，或游戏本体 |

本机属于第二种。README 原将 NACP 列为「可能性低」，实测纠正：**录像字段确实会致命崩溃**（机制推断：自制 NSO 未实现系统录像协议；libnx/hacBrewPack 默认模板也把录像设为 0）。

## 定位方法：canary 单变量隔离

用 kit 的 `--canary`（最小程序，只打印环境信息并写 `sdmc:/switch/clannad-remake/nsp-canary-<标题ID>.txt`）排除游戏本体干扰，每次只改一个元数据变量，对照已知能启动的基准。

基准 **T2** = libnx 模板 npdm + minimal NACP + logo，`0100` 标题 ID，**正常启动**。实测矩阵：

| 包 | 相对基准的唯一改动 | 结果 |
|---|---|---|
| T / T2 | 基准（`05` / `0100` 标题 ID） | 正常 |
| U | 我们的 npdm + full NACP + 无 logo | 崩溃 |
| V1 | 换我们的 npdm（8 MiB 栈） | 正常 |
| V2 | 换 full NACP | 崩溃 |
| V3 | 去掉 logo 段 | 正常 |
| W1 | NACP 仅开「选用户」 | 正常 |
| W2 | NACP 开「选用户 + 录像」 | 崩溃 |
| W3 | NACP 开「选用户 + 账户存档」 | 正常 |

**字节级佐证：**

- 两份 npdm 各 972 字节，仅 2 处不同：主线程栈 `0x800000` vs `0x100000`（META `0x1C` 的 u32）、程序名（`CLANNADRemake` / `CLANNADlibnx`）。权限、syscall 表、ACID 标志、签名区（均为零）、标题 ID 范围**逐字节相同**。栈大小不影响启动（V1 正常）。
- minimal NACP + 6 个字段 == full NACP（`0x4000` 字节完全还原），证明差异集完整。6 字段为：选用户 `0x3025=1`、录像 `0x3035=2`、存档 `0x3080`=64 MiB、日志 `0x3088`=32 MiB、存档上限 `0x3148`=1 GiB、日志上限 `0x3150`=64 MiB。其中**只有录像致命**（W2 崩溃，W1/W3 正常）。

## 构建可用 NSP

前提：Linux 或 WSL、python3、kit 自带 `hacbrewpack`、**你自己主机**导出的 `prod.keys`（绝不提交仓库或分享）。data 文件夹、安装与更新见 README 对应章节。

**配方 A（推荐，保留账户存档）**：先把 `make_nacp.py` 的录像字段改 0（见「结论先行」），再正常构建：

```bash
cd nsp-kit
chmod +x make-nsp.sh make-data.sh hacbrewpack
./make-nsp.sh /path/to/prod.keys            # 精简 NSP，账户存档，录像已关
```

**配方 B（不改代码，存档走 SD 卡）**：

```bash
./make-nsp.sh --no-save /path/to/prod.keys  # minimal NACP：关选用户/录像/账户存档
```

**加 logo（可选，已实测安全）**：

```bash
./make-nsp.sh --logo=目录 /path/to/prod.keys
# 目录里放 NintendoLogo.png（160×40 RGBA PNG）+ StartupMovie.gif（256×80 动画 GIF）
# 可用 hactool --section2dir=logo 从你自己的游戏程序 NCA 取出；任天堂原版 logo 不随 kit 分发
```

标题 ID 均为 `01004C414E4E0000`，覆盖安装即可；精简版需 SD 卡已有 `sdmc:/switch/clannad-remake/data/`。

## 复现诊断（可选）

`./make-nsp.sh --diag /path/to/prod.keys` 一次打出 T/U/A/B/C/D（见 README）。本文 V/W 系列是在单包模式下用 `--canary --npdm-template --no-save --logo --tid <ID> --out <名>` 等上游选项逐个组合打出；「只关录像、保留选用户+存档」的精确 NACP 通过临时修改 `make_nacp.py` 的 `0x3035` 字段实现（即推荐的上游修复）。判读：哪个包崩溃，它相对基准多出的那个字段就是元凶。

## 风险提示

- 仅建议在 **emuMMC + 90DNS**（或 Atmosphère DNS MITM）环境安装自制 NSP；联网 sysMMC 有封号风险。
- `prod.keys` 绝不入库。含原版资源的 NSP/RomFS/data 不得分发。