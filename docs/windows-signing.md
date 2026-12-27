# Windows 公开发行与签名

## 签名预算为零时

**通过 Microsoft Store 发布。** 首次发布软件的个人开发者可从[免费注册入口](https://storedeveloper.microsoft.com/)完成本人身份验证。准备商店分配的包标识，将游戏打成 MSIX 并提交审核。审核通过后，微软免费为商店包签名，玩家从商店安装。GitHub 上现有便携 ZIP 里的独立 EXE 仍需另行签名。[个人注册流程](https://learn.microsoft.com/en-us/windows/apps/publish/whats-new-individual-developer) · [微软签名说明](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options)

当前发行包不内置原作剧本、配音、音乐和影片，由玩家在首次启动时指定自己安装的正版游戏目录，从本机读取所需内容；`standard.pak` 仅包含 remake 自制素材。Key 的公开指引禁止二次使用原作配音，也禁止公开含有大量提取或抄录原作剧本的作品。[Key 二次创作指引](https://key.visualarts.co.jp/guideline) · [微软商店内容政策 §11.2](https://learn.microsoft.com/en-us/windows/apps/publish/store-policies#112-content-including-names-logos-original-and-third-party)

**保留 GitHub 便携 ZIP。** 如果将引擎作为独立开源项目发布，可以向 SignPath Foundation 申请免费公开代码签名。基金会要求项目及其组件采用符合条件的开源许可证，并审核项目和构建来源。仓库中的字体附有许可，引擎在仓库根目录和 `Cargo.toml` 中尚未声明开源许可证。维护者需要先确定有权开放的代码范围和许可证，并准备符合基金会条件的公开构建。获批后才能通过其服务签名。[基金会条件](https://signpath.org/terms) · [申请入口](https://signpath.org/apply)

## 已有签名凭据时制作便携版

在已安装 Python 3 和 Windows SDK 的签名机上，准备好 `tools/package.py` 生成的 ZIP。脚本直接签这个包内的 `clannad-remake.exe`；旧发行包如果仍带独立的 `clannad-updater.exe`，也会一并签，适用于现有的 MinGW 和 MSVC 构建。新版已将更新辅助程序嵌入主程序，正式包由 `tools/package.py --signing-config` 在打包时先签更新辅助程序，再嵌入并签主程序。手动重签 ZIP 只会更新主程序，不会改变已经嵌入的辅助程序，因此需要辅助程序也带签名时应使用打包时的签名配置。首次公开发布前，发布者需要先完成签名机构的身份核验。[微软公开签名指南](https://learn.microsoft.com/zh-cn/windows/apps/package-and-deploy/code-signing-options)

### 通过证书机构签名

向受 Windows 信任的机构申请支持你的个人或组织身份的代码签名证书。按照机构说明连接硬件令牌或登录其云密钥客户端，使证书出现在当前 Windows 用户的“个人”证书存储区。准备该机构提供的 RFC 3161 时间戳地址。

在 Windows SDK 开发者 PowerShell 中，列出可用的代码签名证书，按发布者名称选择自己的指纹。

```powershell
Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert | Select-Object Subject, Thumbprint, NotAfter
$thumbprint = Read-Host '代码签名证书的指纹'
$timestamp = Read-Host '签名机构提供的 RFC 3161 时间戳地址'
python tools/sign_windows_release.py dist/clannad-remake-windows-x64.zip --thumbprint $thumbprint --timestamp-url $timestamp
```

### 通过 Azure 托管签名

先确认发布者地区符合 Azure Public Trust 的申请条件。完成公开身份核验后，创建 **Public Trust** 证书配置文件，并向签名账号授予该配置文件的签名权限。按微软指南安装 x64 签名客户端，登录 Azure，生成指向该配置文件的 metadata.json。[身份核验及地区要求](https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart) · [签名客户端与配置文件格式](https://learn.microsoft.com/en-us/azure/artifact-signing/how-to-signing-integrations)

```powershell
$dlib = Read-Host 'Azure.CodeSigning.Dlib.dll 的完整路径'
python tools/sign_windows_release.py dist/clannad-remake-windows-x64.zip --metadata .\metadata.json --dlib $dlib
```

两种方式均可用 `--signtool` 指定 Windows SDK 中 signtool.exe 的完整路径。私钥由签名机构、令牌或云服务管理。

### 验收并分发

脚本用 SignTool 验证 Authenticode 信任链和时间戳，成功后在原 ZIP 旁写出 `clannad-remake-windows-x64-signed.zip`。在一台开启智能应用控制的干净 Windows 11 上解压，检查 `clannad-remake.exe` 属性里的签名发布者，再双击启动。检查时使用系统默认的受信任根证书。

已拿到同一构建的玩家只需替换签名后的 `clannad-remake.exe`。更新辅助程序已内置在发行包的主程序中，不再单独附带 `clannad-updater.exe`；旧版本留下的该文件会在之后的正常启动中自动清理。完整包包含相同的 `standard.pak` 和其余随附文件。
