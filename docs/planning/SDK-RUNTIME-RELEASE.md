# Steam 与 Paradox SDK 发布

PdxNext 从程序旁的 `runtime/steam/steam_api64.dll` 和 `runtime/paradox/ParadoxModsHost.exe` 加载运行时。正式构建使用随包文件。Debug 构建在对应随包文件缺失时接受绝对路径 `PDXNEXT_STEAM_SDK_DLL` 或 `PDXNEXT_PARADOX_SDK_HOST`。

## 导入固定版本

构建机需要 Rust、Inno Setup 和 .NET 10 SDK。将以下内容放入仓库外或被忽略的 `local-artifacts` 下，设置 `PDXNEXT_SDK_INPUT_DIR` 指向该目录。

| 路径 | 内容 |
| --- | --- |
| `steam/steam_api64.dll` | Valve 官方 Steamworks SDK 归档中 `redistributable_bin/win64/steam_api64.dll` |
| `paradox/` | 同一套 Paradox 桌面 SDK 的 `PDX.SDK.dll`、`PDX.SDK.Contracts.dll`、`PDX.SDK.Network.dll`、`External.dll` |
| `sdk-lock.json` | 原始来源、版本、归档和 DLL 校验值，以及 .NET 运行时版本 |

锁文件的 `platform` 设为 `win-x64`，`dotnet_runtime` 填精确的 .NET 10 补丁版本。为 `steam` 和 `paradox` 分别填写 `version`、`source`、`archive_sha256`、`files`。用 `files` 对象以文件名为键、原始 DLL 的 SHA-256 为值。用 `source` 记录可公开的来源标识。它会出现在成品中，下载令牌和签名 URL 应留在构建机或 CI。

运行 `cargo xtask package`。工具比对 DLL 校验值、检查 x64 PE、以锁定的 .NET 运行时发布 Paradox 宿主并启动它核对 SDK 版本。相同文件装进 Inno 和 ZIP，并附带版本记录和文件校验清单。维护者从 [Valve Steamworks 下载入口](https://partner.steamgames.com/downloads/list) 取得 Valve 归档，从 Paradox 核实的渠道取得桌面 SDK。Skyve 的 2.5.0 文件可用于本地验证，正式来源及更新通知入口待核实。

开发验证时设置 `PDXNEXT_SDK_DEV=1`，此时归档校验值可省略。成品写入 `local-artifacts/sdk-packages/<构建编号>/artifacts`，并标记开发来源。该流程只产出本地安装器与 ZIP。SDK 原文件和构建输出留在本地。

## 发布和更新

1. 维护者核对上游渠道中的新版本。取得有权分发的归档后，核对来源和原始归档校验值，再更新 SDK 输入和锁文件。发布任务从受控 HTTPS 地址读取该输入 ZIP，以 GitHub 仓库变量 `PDXNEXT_SDK_INPUT_SHA256` 校验来源包。下载地址放在仓库密钥 `PDXNEXT_SDK_INPUT_URL`。ZIP 根目录直接放上述三个入口。
2. 用候选输入构建草稿包。验证原生 Steamworks 针对支持的游戏 App ID 初始化及读写入口。用 Paradox 自包含宿主验证匿名目录、已登录订阅下载、云播放集和授权测试主题内的讨论写入。
3. 验证安装版、便携版和一次从旧版升级的路径。核对 `runtime/sdk-versions.json` 与 `release-files.json`，覆盖更新失败和回退。通过后发布带有新 PdxNext 版本号的完整安装包、便携 ZIP 和更新清单。若验收失败，保留上一份稳定发布和对应的锁定输入。
4. 客户端使用现有更新入口，下载与其安装模式匹配的包并校验 SHA-256。用户确认安装后退出并整套换包。全局安装继续通过需用户确认权限的安装器操作。更新助手将上一个完整文件集存到当前更新任务的 previous 目录。如果进程中断后仍有更新记录，再次安装已校验的同一个包会先恢复上一个版本。恢复完成后可再次发起更新。

当前自动化从受控输入导入开始。能否自动获取 Valve 和 Paradox 每个新版，取决于两个平台提供的账户权限与版本渠道。需要登录时，由维护者更新受控输入，客户端的更新步骤相同。
