# CLANNAD remake 功能待办

清单跟踪剧情章节之外的功能和移植工作。Linux 原生版已完成下列 8 项玩家功能。剩余 8 项包括 Windows 4 项、Android 3 项，以及延期的坡道动态 CG。

## 优先修复

- [x] **让「影片声音」控制片头动画。** 片头使用影片音量和静音开关，返回剧情后，配乐使用背景音乐音量。[混音实现](src/audio.rs)

## 阅读与分支

- [x] **从历史中的指定台词继续。** 点击行首箭头，台词和场景倒放至目标句，再从该句继续。可跳过回溯动画。行内的语音按钮仍可单独重听。[原版历史回跳](reference/original/scripts/source/_system_bklog_load.ss) · [当前历史页](src/ui/history.rs)

## 鉴赏与通关反馈

- [x] **CG 鉴赏。** 从标题页的 Extras 进入，按原版顺序浏览全部 68 组、174 张 CG（含差分）。左侧选择场景，右侧可轮播、点缩略图或放大对照。背景随当前 CG 切换，保留光玉和自适应文字颜色。剧情中看过的差分会持久记录。[鉴赏目录](assets/cg-gallery/catalog.json) · [原版 CG 表](reference/original/localization/cgmodetbl.dbs.csv)
- [x] **音乐鉴赏。** 从标题页的 Extras 进入，原版 45 首曲目支持播放、暂停、续播、切歌和进度拖动，可按已听记录筛选。[原版音乐室](reference/original/scripts/source/_system_omake.ss)
- [x] **标题页光玉演出。** 树下光玉随永久进度逐颗出现，集齐 13 颗后播放同步光效和铃声。运行 `python3 tools/preview_title_lights.py 13` 可用临时进度预览，颗数可选 0 到 13。[原版标题脚本](reference/original/scripts/source/_system_title.ss) · [标题绘制](src/ui/title.rs)
- [x] **真结局标题背景。** 看过真结局后，标题切换至有汐的树林重制图。After Story 沿用常驻入口。[原版标题脚本](reference/original/scripts/source/_system_title.ss)
- [x] **按路线选择片尾名单。** 智代、杏、风子使用 `SR_NAME1`，琴美使用 `SR_NAME2`，其余路线使用 `SR_NAME3`。美佐枝片尾先显示樱花与本地化字卡。[原版片尾分支](reference/original/scripts/source/seen9999.ss) · [当前片尾绘制](src/ui/stage.rs)
- [x] **本地成就系统。** 从标题页的 Extras 查看 22 项成就，沿用已审阅的三栏界面。正常游玩解锁时，白底提示立即从左下角滑入并淡入，完整显示 2 秒后向左滑出并淡出。记录保存在本地，章节复查不触发解锁。[本地实现](src/ui/achievements.rs)

## Windows 平台适配

首版面向 Windows 10/11 x64。玩家解压便携 ZIP 后，双击 `clannad-remake.exe` 即可离线游玩学园篇和 After Story。标准剧情、美术、字体、语音、配乐和影片全部内置于可执行文件。玩家选装的 4× 高清包使用 `assets/art-upscaled/4x/`。[现有构建](build.rs) · [高清包加载](src/render/hd_art.rs)

1. [ ] **验证完整标准资源内嵌。** 用全量素材生成 Windows x64 发行版，将 `clannad-remake.exe` 单独复制到空目录。断网后启动，抽查标准立绘、配音、配乐及真结局动画。[当前资源嵌入](build.rs)
2. [ ] **跑通 Windows x64 原生构建。** 在 Windows 上编译并启动，确认 DirectX 12 渲染、WASAPI 播放和本地存档可用。将验证通过的构建步骤接入现有 Windows CI 入口。[构建工作流](.github/workflows/desktop.yml)
3. [ ] **生成便携 ZIP。** 归档内置完整标准资源的 `clannad-remake.exe`，随附说明与许可。4× 高清包独立分发，选装后默认启用，单图缺失时回退到标准图，存读档缩略图使用标准图。[现有打包脚本](tools/package.py)
4. [ ] **用发行包在 Windows 10 和 11 实机验收。** 在未安装开发工具的干净系统中，将发行 ZIP 解压到中文路径，断网双击启动，检查窗口缩放、全屏和键鼠操作。抽查序章和 After Story 的剧情推进、分支、转场、音画同步及跨重启存读档，并验证标准版与高清包两种配置。

## Android 平台适配

目标是直接分发内含完整标准音画的签名 APK，安装后可离线游玩，4× 高清包通过 GitHub Releases 单独提供。Android 已接入 arm64 原生入口、触控、应用私有存档、包内映射和高清 ZIP 导入，复用后台解码、纹理缓存、标准图回退和清单校验；真机性能仍待验收。最低系统 Android 7.0（API 24），以小米 MIX 2 为旧机验收目标。[高清包加载](src/render/hd_art.rs) · [纹理缓存](src/render/textures.rs)

1. [x] **接入 Android 原生入口。** 已复用 Rust 剧情、分支、界面、音频及存档逻辑，接入 Vulkan 优先与 OpenGL ES 备用后端、AAudio 与 OpenSL ES、应用私有存档目录。Android 不编译桌面鼠标示意图的曲线算法，避免旧 Adreno 驱动在初始化时崩溃。Android 11 原生架构模拟器已验证后台暂停、恢复及跨进程重启读档。[窗口与生命周期](src/runtime.rs) · [存档实现](src/persistence.rs)
2. [x] **适配横屏和触控。** 背景等比铺满屏幕，允许裁边；Extras 的插画、纸面及对白底色延伸至屏幕边缘。独立装饰 Logo 使用不受安全区影响的画面坐标，制作人员页的外围纸张和阴影延展至屏幕边缘，内页照片与图文保持原有对齐。立绘、场景特效、厂标、演出字幕及自动消失的提示不受安全区裁剪或位移影响。CG 鉴赏和时间线整页（包括文字、控件、裁切与触控）采用完整屏幕布局；其他页面的对白文字、操作控件与触控坐标保持一致，避开物理刘海、挖孔及可见系统栏。全屏时隐藏系统栏，上划可临时唤出，不为整块手势触发范围预留底部空白。已接入触摸、时间线双指缩放和系统返回，模拟器已验证标题、新游戏、剧情推进、暂停菜单、设置和双击读档。安卓设置页已提供画面、文字、阅读、音频和系统选项。[屏幕布局](src/render/layout.rs) · [显示设置](src/ui/settings.rs)
3. [x] **验证单 APK 的资源和安装。** arm64 调试签名 APK 为 3.96 GB，其中标准音画去重后为 3.80 GB。Android 7.1.1 已验证单 APK 安装、签名、清单、8 个资源分包及原生库加载，Android 11 原生架构测试构建已完成运行验证。MIX 2 的运行验收见第 6 项。[Android 打包](packaging/android/build.py)
4. [x] **导入并加载 4x 素材。** 读取 GitHub Releases 分发的独立 ZIP；尚无可用素材包时显示「选择资源包」，打开系统文件选择器，一次选中多个同版本本地 ZIP。校验后保留访问权限，按需从 ZIP 中读取图片，不复制或整包解压。首次导入成功后立即自动启用，之后记住切换选择；取消或导入失败保留原配置，资源齐全时可用「更换资源包」重新选择；缺少分包或素材过期时显示「资源不完整」，可用「补充资源包」追加同版本分包。重启恢复可访问的分包；缺图、损坏或源图过期回退标准图，存读档缩略图继续用标准版。原始 PNG 哈希单独保留，兼容 APK 内无损 WebP 编码。[安卓导入](packaging/android/HdArtwork.java) · [高清桥接](src/render/hd_art/android.rs)
5. [ ] **控制高清加载开销。** 在后台按实际显示尺寸解码，预取下一张已知需要的图片，快进时丢弃过期请求。控制每帧纹理上传量、解码队列和纹理缓存。高清图准备期间用标准图继续演出。[当前纹理缓存](src/render/textures.rs)
6. [ ] **在 Android 真机验收。** 验证安装、离线启动、剧情推进、分支、转场、音画同步、触控、切后台恢复及跨重启存读档。用中低端设备实测连续快进和多图转场的帧耗时、内存峰值，并检查高清导入、切换和回退。

## 延后制作

- [ ] **4 月 14 日坡道相遇的动态 CG。** 前端已保留风吹头发的样片，待发丝边缘、嘴型和循环衔接都能稳定保留原画效果后再评估。
