CLANNAD 重制版 · Windows 便携版

在 Windows 10 或 11 x64 上，将整个 ZIP 解压到同一个文件夹，双击 clannad-remake.exe 开始游戏。可以使用中文目录名。游戏离线运行，优先使用 DirectX 12，设备初始化失败时尝试 Vulkan。声音通过 Windows 的默认音频设备播放。

Windows  11 的智能应用控制（Smart App Control）大概率会阻止程序运行，可以这样解决：
打开 Windows 安全中心，进入“应用和浏览器控制” ，找到 “智能应用控制设置”，将其关闭；
被阻止是因为ta不认可我的自签名证书，觉得程序有风险；（其实没有）；
如果你确定自己不需要 Windows Defender 的安全防护，你还可以把 windows Defender 也关了；



首次启动时，标题画面会显示「请选择原版游戏安装目录」。可以直接粘贴路径、打开文件夹选择器，或点击「自动查找」读取 Steam 的安装库。在 Steam 库中右键《CLANNAD》，选择「管理」里的「浏览本地文件」，即可找到目录。目前支持官方中文版。

核验通过即可进入游戏。默认从原版目录读取缺少的配乐、角色语音和音效。可选的「游戏资源加速」会在进入游戏后，将所需资源复制到 EXE 同级的 `assets/audio/imported/`，完整导入约需 2 GiB。复制期间可以继续游玩。中途退出会保留选择，下次启动清理临时文件并重新复制。完成后，后续播放自动使用副本。

解压时保留 EXE、`standard.pak` 和 `tools/ffmpeg.exe` 的相对位置。标准包提供美术，也包含真结局 TV 动画的画面和声音。随附工具负责读取原版游戏的片头音轨。便携包已自带此工具，玩家可离线运行。

便携包在 EXE 旁已附带空的 assets 文件夹。选装 4× 高清素材时，把所有高清 ZIP 都解压到这个 assets 文件夹，合并同名目录。完成后应能看到 assets/art-upscaled/4x/manifest.json。重启游戏后可在「Config → 显示与画面 → 高清素材」中切换。缺少高清图的场景使用标准图。

回车或单击推进，右键或 Esc 打开菜单，F5 快速存档，F9 快速读档，F11 切换全屏。存档和设置保存在 %LOCALAPPDATA%\springhill\clannad-remake\data\saves。
