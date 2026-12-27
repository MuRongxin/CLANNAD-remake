# Apple Silicon 本地构建与验收

本流程面向原生 arm64 macOS。针对 `macos_platform` 的 PR 在 Apple Silicon 的 `macos-15` 上构建程序、打包并检查 ZIP。请记录所构建的提交、系统版本、工具版本和编码探针输出，便于在第二台机器重复验证。

## 准备工具与源码

安装 Xcode Command Line Tools、Homebrew、Rust 1.94 或更新版本、Python 3.11 或更新版本（打包使用 tomllib）和 Node.js 18 或更新版本。在已有 fork 检出中切换到待验收的固定提交。以下命令在仓库根目录运行。

```bash
test "$(uname -m)" = arm64
git rev-parse HEAD
sw_vers
xcrun clang --version
rustc -Vv
cargo -V
node -v
python3 -V
python3 -c 'import tomllib'
bash .github/ci/macos-ffmpeg.sh
```

探针将双声道 48 kHz 合成静音用 libvorbis 编码为 Ogg，再用 ffprobe 确认编码格式并解码。如果脚本安装了 Homebrew 的 ffmpeg-full，请在当前构建终端执行脚本打印的 PATH 命令，让 Cargo 的资源导入步骤继承同一工具。

## 本机构建

```bash
export CARGO_BUILD_JOBS=1 CARGO_PROFILE_DEV_DEBUG=0
python3 tools/verify_audio_policy.py --source .
python3 tools/export_timeline.py --check
cargo build --locked
python3 .github/ci/check-macos-layout.py target/debug/clannad-remake
bash .github/ci/macos-executable.sh target/debug/clannad-remake
```

`cargo build --locked` 默认同时构建 `clannad-remake` 与 `clannad-updater`；`tools/package.py` 需要两者同时存在。游戏包会把 `clannad-updater` 放进 `CLANNAD.app/Contents/MacOS/`，与主程序分别 ad-hoc 签名后再封装外层应用包。

macOS 构建将大型美术资源保留为本地读取的描述符，以避免主 Mach-O 映像与 dyld 共享区域重叠。构建时只读取现有资源的元数据，不生成新的美术资源包。交互启动应显式指定包含已获授权的本地资源目录的根路径：

```bash
./target/debug/clannad-remake --resource-root "$PWD"
```

也可使用 CLANNAD_RESOURCE_ROOT。Finder 启动时，程序重新校验用户主动选择的目录并优先使用它；旧版记忆记录仍先检查应用包 Resources 根目录。没有有效目录时显示原生文件夹选择器。所选目录需要包含与构建时的资源路径、长度元数据相符的文件；正式包内含标准资源，配置保存在用户数据目录。原版游戏安装目录仍由音频设置单独选择。命令行音频策略检查不依赖美术资源根。若游玩期间资源丢失或解码失败，程序将尝试按正常退出规则保存可继续的进度，并在下次启动时提示重新选择目录；也可在无显式资源根参数时使用 `--reselect-resource-root`（覆盖环境变量）。macOS 使用系统窗口边框与标题栏进行移动和缩放，避免不支持的自定义拖拽调整接口。

如选择可选的「游戏资源加速」，macOS 将核验后的导入存放在
`~/Library/Application Support/org.springhill.clannad-remake/assets/audio/imported/current`，不写入应用包或可执行文件目录。已有旧位置的导入仍可只读使用，不会自动迁移或删除。再次导入在独立暂存目录完成核验后原子替换；取消、核验失败或文件系统不支持原子交换时保留原导入。

**自动导入**可在 Config → 显示与画面中点击「素材清晰度」右侧的当前画质，选择「导入高清素材」后选取一个或多个 2× 或 4× ZIP。游戏校验后自动解压到 `~/Library/Application Support/org.springhill.clannad-remake/assets/art-upscaled/imported/`，无需重启。缺图时可查看涉及章节并补包，2× 齐全后可分批升级至 4×。每张图依次尝试 4×、2×、标准图。

**应用内更新**在「环境设置 → 系统 → 检查更新」中统一提供游戏程序、内容更新、高清素材和追加篇章（《智代 After》）。游戏程序下载并校验后选择「立即安装」，会先保存进度再退出，由 `Contents/MacOS/clannad-updater` 等旧进程结束后替换整个 `CLANNAD.app` 并重新启动；新版首次画面正常才清除旧版本备份，失败会自动回退。更新只处理 `.app` 包内文件与暂存目录，保留存档、设置、原版目录、自定义美术和已安装的篇章；旧版残留文件会从应用包中清理，避免破坏签名封印。若应用位于只读位置或没有写权限，更新会在修改前失败并提示；此时请将 `CLANNAD.app` 移到可写目录，或从发布页重新下载完整 ZIP 手动替换。失败详情写入 `~/Library/Application Support/org.springhill.clannad-remake/downloads/staged-game/<版本>/update-error.txt`，下次正常启动会清理过期暂存。

**智代 After** 需在检查更新的「追加篇章」下载或导入篇章 ZIP，并在「Extras → 智代 After」选择《智代 After》原版安装目录。通关本篇智代线后才会提示进入；篇章与本篇独立保存存档、已读记录、时间线和成就。原版语音仍从玩家目录读取，请保留该目录。

**macOS 直读模式**可直接读取同版本的 4× ZIP。点击「直接读取 4× ZIP」，按需追加、更换或取消直读。点击「说明」可打开教程。直读需要保留所选 ZIP，重启后会恢复选择。取消直读会保留原 ZIP 和已解压导入的图片。仍可从选定的外部资源根或 `~/Library/Application Support/org.springhill.clannad-remake/assets/` 读取手动安装的高清素材，优先使用外部目录。无需修改已签名的 `CLANNAD.app`。 [4× 高清包发行页](https://github.com/MuRongxin/CLANNAD-remake/releases/tag/art-4x-20261126)

## 应用包结构与更新器

`CLANNAD.app/Contents/MacOS/` 包含主程序 `clannad-remake` 和独立更新程序 `clannad-updater`；两者都由打包器在封装外层应用包前 ad-hoc 签名，`Contents/_CodeSignature/CodeResources` 封印包含两者。`licenses/reallive/` 随包附带 RealLive 剧本解码所用 MPL-2.0 许可与对应源文件副本，`licenses/ffmpeg/` 记录助手来源。更新程序只替换 `.app` 内的文件，因此发布包自带的签名在更新后仍然有效；若系统在更新时报告签名或写权限错误，请从发布页重新下载完整应用包。

无需复制游戏资源即可验证通用打包逻辑，运行以下合成夹具测试：

```bash
python3 -m unittest discover -s tools -p test_macos_bundle.py -v
```

非 macOS 环境验证模拟 Mach-O 工具和签名返回、ZIP 文件清单、权限、错误处理、失败清理与重试。Apple Silicon macOS 还会编译无游戏内容的最小测试程序，使用与生产打包相同的流程签名 app，解压检查权限、架构、系统最低版本、系统库依赖和签名，随后启动该测试程序。这不代表实际游戏启动成功。

如已核实可打包的内容权利，才可在本机运行 `python3 tools/package.py --profile debug` 创建游戏应用包。macOS 打包要求使用与真实 Mach-O 单一架构相符的原生 Python（ARM64 主机不可用 Rosetta），检查 Mach-O 文件类型、最低 macOS 版本及系统库依赖；最低版本记录到 Info.plist，并不等于该版本已有实机测试。当前最小 app 不包含第三方动态库，因此拒绝 Homebrew、本地构建路径和 @rpath 依赖。

### Apple Silicon 游戏包

使用 `python3 tools/package.py --profile release --signing-config 签名配置路径` 生成正式 ZIP。打包器根据当前可执行文件的清单复制标准素材到 `CLANNAD.app/Contents/Resources`，并构建原生 FFmpeg 助手放入 `Contents/Helpers/ffmpeg`。助手的源码、许可证和构建记录位于 ZIP 的 `licenses/ffmpeg/`。助手支持原版主篇影片（WMA/ASF/Theora）读取，以及把《智代 After》原版 `mov/op00.mpg`（MPEG-PS：mpeg1video + mp2）转换为 MJPEG 画面与 PCM 音轨；构建脚本的自检会验证合成 WMA2/ASF 与 MPEG-PS 夹具。修改助手配置后需在 macOS CI 重建，并在实机验证《智代 After》片头导入。本机开发可用 `--profile debug` 验证同一套打包流程。

玩家完整解压 ZIP，从 Finder 打开 `CLANNAD.app`，首次启动时选择自己的《CLANNAD》原版游戏目录。玩家无需另装 FFmpeg。若要单独测试自选素材或预编译助手，可显式指定 `--bundle-resource-root` 或 `--bundle-audio-helper`，产物使用独立的 `-local` 文件名。

打包在 dist 内唯一私有临时目录完成；先写入 plist 和可执行文件，再暂存并验证显式选择的资源及助手（如有），然后对整个 app 做本机 ad-hoc 签名，验证签名资源封印，生成 ZIP 后实际解压校验 plist、文件清单、所有文件的字节内容和权限、Mach-O 元数据及签名。通过后才公布版本目录、签名附属文件及 ZIP（ZIP 为完成标志）；正常失败撤回本次新建文件，不覆盖或复用已有完整输出。强制终止或电源故障发生于多文件发布的极短间隙时，仍需人工检查没有 ZIP 完成标志的残留版本目录或附属文件后再处理，打包器不会自动删除未知已有路径。ad-hoc 签名不是 Developer ID 或公证；正式 release 的发布者归档签名仍需既有签名配置，并在公布前完成。应用包未验证内容授权前不得上传或公开分发。

实际包的结构、权限、架构、动态依赖与签名已有上述自动检查；仍需在新的空目录解压，并用明确的本地资源根目录从终端启动进行预验收。随后从 Finder 双击解压后的应用，验证资源根目录选择、取消、重新打开、配置持久化和原版资源设置。正式发布由上游作者负责。macOS 应用包需要嵌入签名更新清单公钥 `CLANNAD_MANIFEST_PUBLIC_HEX` 才能使用游戏内自更新；`.github/workflows/macos.yml` 会从可选的 `CLANNAD_MANIFEST_ED25519_PEM` secret 或仓库变量 `CLANNAD_MANIFEST_PUBLIC_HEX` 推导公钥，未配置时构建仍可完成，但游戏内「游戏程序」只提示手动下载。发布时 `.github/ci/release.py` 在 `ORIGINAL-SHA256SUMS-macos-arm64.txt` 写入 `# size` 和 `# payload` 注释，主分支更新清单据此生成 macOS 的 `payload_sha256` 并启用暂存/替换安装。

## 实机验收记录

记录机型、macOS 版本、提交、ZIP 的 SHA-256 和测试日期。使用干净用户配置以及玩家自备的原版目录。为每项记录观察结果和证据位置。

1. 从 Finder 冷启动并进入资源设置，记录首次启动提示。
2. 选择原版路径或手动输入，记录校验、首次及再次导入、取消导入和再次打开的结果。确认导入只写入用户数据目录，应用签名和内容不变；第二次导入失败时原导入仍可读取。
3. 进入剧情，观察文本、立绘、背景、音乐与语音，在选项处分支并记录所选项及结果。
4. 保存至指定槽位，完全退出后重开，读档并核对章节、文本及选项状态。

Finder 的 PATH、资源目录选择和存档持久化均需在实机上核验。FFmpeg 运行时按顺序探测应用包内经授权提供的助手、Homebrew 标准路径和 PATH 候选，跳过不能处理所需音轨的工具；单候选探测最长 3 秒、总探测最长 15 秒。若没有选择且通过验证的包内助手，初次使用需要可用的外部 FFmpeg；仍需实机验证完整导入及播放，包括使用包内助手导入《智代 After》原版 `mov/op00.mpg` 片头。
