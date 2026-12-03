CLANNAD 重制版 Switch NSP 制作包（nsp-kit）

在 Linux 或 WSL 中运行（需要 git、python3，约 15 GB 空间）：

    chmod +x make-nsp.sh hacbrewpack
    ./make-nsp.sh /你的/prod.keys

prod.keys 必须用 Lockpick_RCM 从你自己的主机导出，切勿分享。
脚本会按 romfs-src/COMMIT 只下载需要的素材，打包 RomFS，再用 hacbrewpack 生成 CLANNAD.nsp。
已有同一提交的仓库时可省去下载：./make-nsp.sh /你的/prod.keys /仓库路径
生成的 NSP 含原作素材，仅限自己的主机使用，不要分发。详见仓库 switch/README.md。
