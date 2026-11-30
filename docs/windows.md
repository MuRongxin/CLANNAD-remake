CLANNAD 重制版 · Windows 便携版

在 Windows 10 或 11 x64 上，将整个 ZIP 解压到同一个文件夹，双击 clannad-remake.exe 开始游戏。可以使用中文目录名。游戏离线运行，优先使用 DirectX 12，设备初始化失败时尝试 Vulkan。声音通过 Windows 的默认音频设备播放。

Windows 11 的智能应用控制（Smart App Control，简称 SAC）可能会阻止游戏启动。使用自签名证书的版本可能无法获得 SAC 信任；仅凭这条提示无法判断文件是否含有恶意软件。

如果你已确认安装包来源可信，并决定对整台电脑关闭 SAC，请打开「Windows 安全中心 → 应用和浏览器控制 → 智能应用控制设置」，选择「关闭」，然后重新启动游戏。Microsoft Defender 防病毒可以保持开启。

请将 standard.pak 与 clannad-remake.exe 放在一起。剧情和字体随程序提供，章节美术、配音、配乐与影片使用标准资源包。更新游戏时请一起替换这两个文件。资源包超过 4 GiB，解压位置可选 NTFS 或 exFAT。

便携包在 EXE 旁已附带空的 assets 文件夹。选装 4× 高清素材时，把所有高清 ZIP 都解压到这个 assets 文件夹，合并同名目录。完成后应能看到 assets/art-upscaled/4x/manifest.json。重启游戏后可在「Config → 显示与画面 → 高清素材」中切换。缺少高清图的场景使用标准图。

回车或单击推进，右键或 Esc 打开菜单，F5 快速存档，F9 快速读档，F11 切换全屏。存档和设置保存在 %LOCALAPPDATA%\springhill\clannad-remake\data\saves。
