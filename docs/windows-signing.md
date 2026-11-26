# Windows 便携版公开签名

在已安装 Python 3 和 Windows SDK 的签名机上，准备好 `tools/package.py` 生成的 ZIP。脚本直接签这个包内的 EXE，适用于现有的 MinGW 和 MSVC 构建。首次公开发布前，发布者需要先完成签名机构的身份核验。[微软公开签名指南](https://learn.microsoft.com/zh-cn/windows/apps/package-and-deploy/code-signing-options)

## 通过证书机构签名

向受 Windows 信任的机构申请支持你的个人或组织身份的代码签名证书。按照机构说明连接硬件令牌或登录其云密钥客户端，使证书出现在当前 Windows 用户的“个人”证书存储区。准备该机构提供的 RFC 3161 时间戳地址。

在 Windows SDK 开发者 PowerShell 中，列出可用的代码签名证书，按发布者名称选择自己的指纹。

```powershell
Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert | Select-Object Subject, Thumbprint, NotAfter
$thumbprint = Read-Host '代码签名证书的指纹'
$timestamp = Read-Host '签名机构提供的 RFC 3161 时间戳地址'
python tools/sign_windows_release.py dist/clannad-remake-windows-x64.zip --thumbprint $thumbprint --timestamp-url $timestamp
```

## 通过 Azure 托管签名

先确认发布者地区符合 Azure Public Trust 的申请条件。完成公开身份核验后，创建 **Public Trust** 证书配置文件，并向签名账号授予该配置文件的签名权限。按微软指南安装 x64 签名客户端，登录 Azure，生成指向该配置文件的 metadata.json。[身份核验及地区要求](https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart) · [签名客户端与配置文件格式](https://learn.microsoft.com/en-us/azure/artifact-signing/how-to-signing-integrations)

```powershell
$dlib = Read-Host 'Azure.CodeSigning.Dlib.dll 的完整路径'
python tools/sign_windows_release.py dist/clannad-remake-windows-x64.zip --metadata .\metadata.json --dlib $dlib
```

两种方式均可用 `--signtool` 指定 Windows SDK 中 signtool.exe 的完整路径。私钥由签名机构、令牌或云服务管理。

## 验收并分发

脚本用 SignTool 验证 Authenticode 信任链和时间戳，成功后在原 ZIP 旁写出 `clannad-remake-windows-x64-signed.zip`。在一台开启智能应用控制的干净 Windows 11 上解压，检查 EXE 属性里的签名发布者，再双击启动。检查时使用系统默认的受信任根证书。

已拿到同一构建的玩家只需替换签名后的 `clannad-remake.exe`。完整包包含相同的 `standard.pak` 和其余随附文件。
