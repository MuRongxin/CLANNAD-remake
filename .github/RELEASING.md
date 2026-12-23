# 自动构建与发布

推送 `v主版本.次版本.修订号` 标签时，**Build game release** 只构建和发布 Linux、Windows、Android 三个平台。手动运行此流程及测试草稿也使用同一范围。日常 push 和 PR 继续运行现有检查。

| 游戏包 | 源码 | 构建环境 |
| --- | --- | --- |
| Linux x86_64 | 版本标签指向的提交 | Ubuntu 24.04 |
| Windows x64 | `windows_platform` | Ubuntu 24.04，MinGW 交叉编译 |
| Android ARM64 | `android_platform` | Ubuntu 24.04，JDK 17、Android SDK 35、NDK r27 |

构建开始时固定上述三个平台的提交，核对发布者，并将提交写进 Release 说明。三者的 `Cargo.toml` 版本必须与标签一致。发布流程无需读取 Apple 平台分支。

默认构建和公开发行包不得嵌入或携带原版游戏音频。构建前检查源分支的 `packaging/audio-policy.json` 和 Git 跟踪文件，打包前检查可执行文件的外部音频构建标记；Linux CI 还会验证缺少本地音频时必须要求原版目录。尚未迁移此约束的平台分支会被发布流程拦截，须在 Linux 用户验收、同步并验证各平台后再发布。已有旧发行包不会由这次修改自动替换。

## 首次配置签名

正式打包必须沿用现有 Murongxin 证书，证书指纹已固定。缺少密钥或指纹不符会在编译前失败，不会生成替代密钥。

使用拥有仓库 Secrets 写入权限的 GitHub CLI 登录，然后在保存着原有签名配置的机器上执行：

```bash
gh auth login
python3 .github/ci/configure_signing.py
```

脚本校验证书后，将现有密钥和密码加密写入仓库 Actions Secrets：

- `CLANNAD_RELEASE_P12_BASE64`
- `CLANNAD_RELEASE_PASSWORD`

私钥不会提交到 Git、写入命令参数或上传到 Release；构建机临时文件在任务结束时删除。无需额外提供发布 token，工作流使用该次运行的 `GITHUB_TOKEN`。

## 发布新版本

1. 完成并推送各平台分支的修改，按上面的要求核对版本号，例如 `2.2.0`。
2. 在包含这些版本信息的 `main` 提交上创建标签并推送：

   ```bash
   git tag v2.2.0
   git push origin v2.2.0
   ```

3. 工作流检查版本和签名，创建未公开的 Release 草稿。各平台并行构建，分卷和 APK 以 `ci-pending-` 前缀暂存在同一草稿中。
4. 三个平台构建成功后，按 Linux、Windows、Android 的顺序逐个上传正式附件。下载表和校验清单沿用这个顺序，GitHub 的 Assets 列表按文件名显示。每卷校验通过后移除对应的暂存文件，最后写入两份校验清单。
5. 全部校验通过后才公开 Release。中途失败会保留草稿，重试时跳过已按顺序上传且校验一致的附件。已发布版本不会被覆盖。

Android 签名 APK 小于 **2 GiB** 时直接提供下载，达到上限时才按 **2000 MiB** 分卷。桌面游戏包按 **2000 MiB** 分卷。下载同平台全部分卷后用 7-Zip 打开 `.7z.001`。最终附带 `SHA256SUMS.txt` 和 `ORIGINAL-SHA256SUMS.txt`，不发布签名旁文件、证书或开发记录。包直接上传 Release 草稿，不另外长期保留整套 Actions artifacts。

## 单独构建 macOS 或 iPad

打开 [Build standalone Apple package](https://github.com/MuRongxin/CLANNAD-remake/actions/workflows/apple.yml)，点击 **Run workflow**，分支保持 `main`，选择一个平台后确认运行。

`main` 只提供手动入口。所选平台分支负责构建，工作流和源码使用同一提交。成功后在该次运行的 **Artifacts** 下载，文件保留 7 天。不会创建标签、Release 或更新通知。

- `macos-arm64` 使用 `macos_platform`，面向 Apple Silicon，采用临时签名，未经 Apple 公证。
- `ios-arm64` 使用 `ios_platform`，提供未签名 IPA 和同次构建的 `standard.pak` 资源分卷，每卷最多 **1800 MiB**。

## 版本清单

正式打包发布或手动更新 Release 后，**Publish update index** 校验附件与 SHA256 清单，按平台选取最新正式版，分别记录 `art-2x-YYYYMMDD` 和 `art-4x-YYYYMMDD`。独立分支 `updates` 只保存 [updates.json](https://raw.githubusercontent.com/MuRongxin/CLANNAD-remake/updates/updates.json)。草稿和预发布不会进入清单。校验失败时保留原文件，修正附件后可在 Actions 中从 `main` 手动重跑该工作流。

某个平台缺席时，更新清单继续指向该平台上一次有安装包的正式版。高清包和独立美术补丁的命名保持不变。

下载服务器通过 `python3 mirror_updates.py /path/to/share/updates.json --interval 600` 每十分钟同步一次，使用仓库中的 [同步脚本](ci/mirror_updates.py)，无需 GitHub 令牌。公开目录与上级临时目录应在同一文件系统上，以便校验成功后原子替换。省略 `--interval` 可单次同步。

## 独立美术更新（Linux、Windows、macOS、Android、iPad）

支持此功能的游戏版本可以在「环境设置 → 系统 → 检查更新 → 美术更新」中在线更新，也可通过「本地导入」选择一个 ZIP 或多张图片。初次使用需要安装带此入口的游戏。仅替换重绘版立绘、剧情 CG 和背景，原版模式沿用玩家自己的资源。已安装的高清图按每张图的源文件哈希匹配，失配时优先显示新标准图。

点击「立即更新」后，游戏优先通过 [GH-Proxy](https://gh-proxy.com/docs/github-accelerator) 下载美术 ZIP，代理会收到玩家的 IP 和公开附件地址。下载或校验失败时自动改为直连 GitHub 重新下载。两条线路都失败时，可点「前往 GitHub」打开对应发布页，下载 ZIP 后通过「本地导入」安装。版本、文件大小和 SHA-256 只从 GitHub Raw 或 [GitHub Contents API](https://docs.github.com/en/rest/repos/contents#get-repository-content) 获取。

同一游戏版本的五个平台共用一份美术补丁。发布前确认各平台的受影响源图与基准版本一致，校验以打包前的 PNG 为准。游戏只读取适合自身版本的补丁，源图不匹配时整批拒绝安装。Switch 保留 SD 卡离线清单，不接入美术更新。

**少量修图可以直接分发图片。** 使用原资源编号作为文件名，如 `CGNG10.png` 或 `CGNG10.webp`，保留原尺寸和透明区域。请按文件原样发送，避免聊天软件改名或压缩。玩家可以一次选一张或多张静态图片，同批不能重复编号或混选 ZIP。整批校验通过后才生效。再次导入同编号图片会替换上次的版本。单图导入不改变美术包修订号。后续 ZIP 只在对应底图内容有变化时取代手动修正。

**需要游戏内在线更新时，发布累计 ZIP。**

1. 在对应游戏版本的工作区准备好要发布的图片。用 Python 3.11 或以上运行 `python3 tools/build_art_patch.py --base vX.Y.Z --revision 1`。基准选用玩家安装的完整发行版标签或对应提交。脚本比较工作区（含未提交修改）与基准的同路径 PNG。新增、删除、改名的资源不在更新范围内，尺寸或立绘定位发生变化时应随程序发布。
2. 检查 `dist/patch-vX.Y.Z-1/` 中的 ZIP 和 `SHA256SUMS.txt`。在隔离的原发行版上试导入。每次使用相同的基础版本并递增修订号，完整替换上一份补丁，玩家可直接跳至最新版。单包上限 512 MiB、1024 张，每张上限 64 MiB。
3. 用标签 `patch-vX.Y.Z-1` 创建正式 Release，上传目录中的两个文件，取消设为最新发行版。可在「更新内容」二级标题下列出变更。发布后由 **Publish update index** 写入对应游戏版本的美术更新，在线下载会额外校验 ZIP 的 SHA-256。手动分发只需提供原样的 ZIP，提醒玩家从可信来源获取。

## 手动验证与构建

在 Actions → **Build game release** → **Run workflow**，选择 `main`，填写已有版本标签：

- 勾选 **validate_only** 只检查源提交、版本和签名，不编译、不创建 Release。请使用与平台分支版本匹配的标签。
- **test_build** 使用各平台分支的当前提交完整试跑，`tag` 填源码版本（例如 `v2.0.0`）。生成独立的 `build-test-v2.0.0-运行编号` 标签和草稿，保留游戏版本号。即使勾选 publish，也不会公开测试草稿。草稿的临时链接会随编辑变化，请按表格列出的文件名末尾从 Assets 下载。验证完成后可删除该草稿和专用测试标签，保留正式版本。
- **publish**：全部成功后公开；不勾选则保留草稿，供维护者先下载检查。

正式构建要求填写尚未发布的版本标签。重试草稿时，各平台固定提交必须与草稿记录相同；若分支已经变化，先检查并删除旧草稿，再重新发起。需要重试某一失败任务时，优先使用 Actions 的 **Re-run failed jobs**，沿用本次固定提交。
