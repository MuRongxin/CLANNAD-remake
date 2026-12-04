CLANNAD 重制版 Switch NSP 制作包（nsp-kit）

在 Linux 或 WSL 中运行。prod.keys 必须用 Lockpick_RCM 从你自己的主机导出，切勿分享。

1) 精简 NSP（默认，推荐）：只含程序，几十 MB，不需要素材和 git：

    chmod +x make-nsp.sh make-data.sh hacbrewpack
    ./make-nsp.sh /你的/prod.keys            # → CLANNAD.nsp

   游戏数据放在 SD 卡 sdmc:/switch/clannad-remake/data/。以后更新只需重装这个小 NSP。

2) 准备 SD 卡数据（第一次，或数据版本变化时）：

    ./make-data.sh                           # → data/（约 4.8 GB，需要 git、python3）

   把 data/ 里的全部内容复制到 sdmc:/switch/clannad-remake/data/。

   以前用 --full 方式做过完整 NSP、手里还有 work/romfs 的话，不必重新打包：

    ./make-data.sh --update /旧kit/work/romfs   # 只补 text/ 里的字体等文件和 ASSETS_VERSION

   然后把那个 romfs 文件夹的全部内容复制到 sdmc:/switch/clannad-remake/data/。

3) 完整 NSP（旧方式，数据都在 NSP 里，约 5 GB）：

    ./make-nsp.sh --full /你的/prod.keys     # → CLANNAD-full.nsp

两种 NSP 标题 ID 相同，可以互相覆盖安装，存档保留。
生成的数据和完整 NSP 含原作素材，仅限自己的主机使用，不要分发。详见仓库 switch/README.md。
