# 都市天际线 II 缺失下载与 Skyve 对照

公开源码基线为 Skyve-CS2 079de7a。桌面端源码依赖独立的 pdx-sdk-csharp 工程，调用 SDK 的 Context.Create，使用 Live 和 cities_skylines_2，按实际运行系统及 Steam、Epic 或 Microsoft 商店选择平台和生态。它使用游戏的 .pdxsdk/<平台用户标识> 和 .cache/Mods。账户调用先尝试 SDK Account.Startup，也有用户主动输入邮箱和密码的 SDK 登录入口。游戏内伴随 Mod 可从游戏的 PlatformManager 获取平台用户目录标识。桌面端自己调用 SDK 列表、订阅和下载状态接口。[桌面端 SDK](https://github.com/JadHajjar/Skyve-CS2/blob/079de7a69a7065a8c0e52a0f34bb0522c4c49c38/Skyve.Systems.CS2/Services/WorkshopService.cs) · [游戏内目录设置](https://github.com/JadHajjar/Skyve-CS2/blob/079de7a69a7065a8c0e52a0f34bb0522c4c49c38/Skyve.Mod.CS2/FolderSettings.cs)

Skyve 导入 JSON 后创建一个播放集，向该集添加内容，最终调用 SubscribeBulk。本地文件因此可以作为导入来源。公开实现未提供跳过平台播放集的独立下载入口。PdxNext 生成的文件只包含已启用且缺失的 Paradox 条目，保留顺序，使用 Skyve 的 PdxPlaysetImport 格式。[导入实现](https://github.com/JadHajjar/Skyve-CS2/blob/079de7a69a7065a8c0e52a0f34bb0522c4c49c38/Skyve.Systems.CS2/Managers/PlaysetManager.cs#L337) · [格式](https://github.com/JadHajjar/Skyve-CS2/blob/079de7a69a7065a8c0e52a0f34bb0522c4c49c38/Skyve.Domain.CS2/Paradox/PdxPlaysetImport.cs)

旧版 SDK 1.31.0 在云端播放集列表阶段被拒绝。用同一有效会话对照，单独带 SDK 版本或都市 II 游戏标识时均读到两个播放集，两项同时带上返回 HTTP 403。补充本机真实游戏版本后仍返回 403。

同一账号在 Paradox Mods 官网成功下载 Skyve。下载包中的桌面 SDK 2.5.0 可独立运行。PdxNext 宿主已迁移到这个 SDK 接口，使用 SDK 登录、云端读取和下载管理，保留账号隔离及既有法律文件确认记录。新版宿主读到两个真实云端播放集，已订阅 Mod 76546 的成员读回及 SDK 下载通过，隔离 SDK 目录收到 93,931 字节。随后通过正式下载服务执行缺失项预览、修复下载、隔离游戏目录安装和安装扫描，确认任务完成且能识别安装目录。另用真实播放集验证了下载暂停时的云端元数据导入，未写云端或下载其他 Mod。真实新订阅尚未验收。

此前用独立数据根从实际播放集按钮打开面板并导出 39 项。校验了 JSON 格式版本、ID、原顺序、启用状态和禁用项排除。宿主文件隔离自测通过。真实 Skyve 导入、订阅和写游戏目录尚未执行。
