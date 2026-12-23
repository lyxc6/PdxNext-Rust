# 都市天际线 II 缺失下载与 Skyve 对照

公开源码基线为 Skyve-CS2 079de7a。桌面端源码依赖独立的 pdx-sdk-csharp 工程，调用 SDK 的 Context.Create，使用 Live 和 cities_skylines_2，按实际运行系统及 Steam、Epic 或 Microsoft 商店选择平台和生态。它使用游戏的 .pdxsdk/<平台用户标识> 和 .cache/Mods。账户调用先尝试 SDK Account.Startup，也有用户主动输入邮箱和密码的 SDK 登录入口。游戏内伴随 Mod 可从游戏的 PlatformManager 获取平台用户目录标识。桌面端自己调用 SDK 列表、订阅和下载状态接口。[桌面端 SDK](https://github.com/JadHajjar/Skyve-CS2/blob/079de7a69a7065a8c0e52a0f34bb0522c4c49c38/Skyve.Systems.CS2/Services/WorkshopService.cs) · [游戏内目录设置](https://github.com/JadHajjar/Skyve-CS2/blob/079de7a69a7065a8c0e52a0f34bb0522c4c49c38/Skyve.Mod.CS2/FolderSettings.cs)

Skyve 导入 JSON 后创建一个播放集，向该集添加内容，最终调用 SubscribeBulk。本地文件因此可以作为导入来源。公开实现未提供跳过平台播放集的独立下载入口。PdxNext 生成的文件只包含已启用且缺失的 Paradox 条目，保留顺序，使用 Skyve 的 PdxPlaysetImport 格式。[导入实现](https://github.com/JadHajjar/Skyve-CS2/blob/079de7a69a7065a8c0e52a0f34bb0522c4c49c38/Skyve.Systems.CS2/Managers/PlaysetManager.cs#L337) · [格式](https://github.com/JadHajjar/Skyve-CS2/blob/079de7a69a7065a8c0e52a0f34bb0522c4c49c38/Skyve.Domain.CS2/Paradox/PdxPlaysetImport.cs)

PdxNext 用现有启动器会话复测。SDK 校验身份成功，待确认法律文件为 0。ListAllPlaysets(includeOnline: true) 内部对命名空间的云端播放集发起 GET，服务端返回 forbidden / forbidden-access。拒绝发生在列表读取阶段。公开源码无法证明确切的权限策略，也无法证明 Skyve 的 SDK 登录能为 PdxNext 获得同等权限。直接下载需要 Paradox 提供适用于 PdxNext 的 SDK 和授权流程，并以只读列表和成员查询重新验收。

本轮用独立数据根从实际播放集按钮打开面板并导出 39 项。校验了 JSON 格式版本、ID、原顺序、启用状态和禁用项排除。宿主文件隔离自测通过。真实 Skyve 导入、订阅和写游戏目录尚未执行。本人可用已登录的 Skyve 打开播放集导入，粘贴导出的文件路径，确认将创建新集及订阅范围。下载结束后回 PdxNext 刷新，由本地 Mod 扫描确认文件。
