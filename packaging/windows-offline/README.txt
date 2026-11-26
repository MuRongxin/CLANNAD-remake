CLANNAD · Windows x64 离线源码启动包

将整个 ZIP 解压到可写的 NTFS 或 exFAT 文件夹，例如 D:\CLANNAD。在该目录双击 launch.cmd。
首启会用随包的 Rust 工具链和 LLVM 链接器在本机编译游戏。编译完成后会自动打开游戏窗口。
工具、Cargo 依赖和标准音画均已备齐，首次编译可断网。请为解压和 Cargo 构建缓存预留磁盘空间。
后续同样双击 launch.cmd，会复用 target 中的构建结果。游戏存档位于 %LOCALAPPDATA%\springhill\clannad-remake\data\saves。

可在解压目录的 PowerShell 中运行 .\launch.cmd --verify-resources 校验资源包。成功时输出 STANDARD_PACK_OK。
本机 Windows 安全策略同样适用于脚本、随包的工具和编译出的程序。
