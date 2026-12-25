# Paradox Mods 游戏能力与 SDK 核查（阶段一）

核查时间：2026-12-23，Asia/Shanghai。记录旧版启动器源码、本机 SDK、官方匿名目录和当前分支的接入结果。涉及账号和游戏的数据只做只读核对。

## 当前分支结果

- 创意工坊使用官方匿名目录，可以按游戏搜索、筛选、排序、翻页、查看详情和读取带获取时间的缓存。《都市：天际线 II》直接打开 Paradox Mods，有 Steam 工坊和 Paradox 公开目录的游戏可切换来源。表中的公开目录有内容只证明可浏览，游戏内加载和云端能力须分别实测。
- Windows 独立宿主在 .NET 10 上使用桌面 SDK 2.5.0。都市 II 匿名启动、搜索、关闭及重新启动已通过。使用真实账号确认了在线列表与已有订阅下载，见 [下载核查](CS2-SKYVE-DOWNLOADS.md)。
- 账号页接入 Paradox 登录、DPAPI 会话恢复、续期、切换与本地退出。SDK 已使用真实启动器会话登录。会话从标准输入交给 SDK，由自定义 `IDiskIO` 保存在进程内存。正式包使用随包的宿主和运行时，Debug 构建可通过 `PDXNEXT_PARADOX_SDK_HOST` 指向本机宿主。见 [SDK 发布流程](../planning/SDK-RUNTIME-RELEASE.md)。
- 播放集已接显式绑定、差异预览、同步基线和 CS2 下载队列。使用可替换的后端验证异常与重试。官方 SDK 的云端排序、启用和退订调用未提供经验证的版本条件，产品多项云端同步写入仍受限。真实游戏安装内容和加载须用授权账号及隔离游戏目录验证。逐项状态见 [验收矩阵](FEATURE-MATRIX.md)。

### 本机授权验收的宿主入口

当前宿主使用 Paradox SDK 2.5.0 的桌面版接口。最新版 Skyve 在 Paradox Mods 官网提供的下载包中，四个桌面程序集位于 `.App/`。都市 II 游戏目录中的 Unity 版程序集适用于游戏进程。

用 .NET 10 或兼容 SDK 构建 `tools/paradox-mods-host/ParadoxModsHost.csproj`，通过 MSBuild 参数 `-p:PdxSdkDir=<四个 DLL 的本机目录>` 指定依赖，把输出设到 `local-artifacts`。将 `PDXNEXT_PARADOX_SDK_HOST` 指向构建出的 `ParadoxModsHost.exe` 的绝对路径。可用 `ParadoxModsHost.exe --self-test-io <空目录的绝对路径>` 独立核对内存会话文件。产品入口在「设置 → 账号」和「播放集 → 云端播放集」。启动器数据根和测试游戏的 Mod 目录需要分别隔离。

以下章节保留接入前的能力核查，作为逐款目录和旧版实现出处。

## 结论与边界

- **Rust 当前产品没有接入 Paradox Mods。** `src/contracts/mod.rs:82` 的能力表仅有 `workshop` 布尔值，来源枚举为 `local / workshop / registered / built_in`。`src/workshop` 是 Steam 创意工坊。CS2 的 Paradox 目录扫描和 `playset_config.json` 是本地管理，不能视为在线登录、订阅、下载或云同步已经实现。
- **旧版有两个通道。** `PdxModsClient` 的匿名 REST 浏览与详情无需 SDK；旧版说明登录态订阅、下载已转给 `PdxSdkHost`，而 REST 的订阅写函数仍保留在源码。仅据源码不能确认两条写路径的运行时优先级；没有调用任何一条。参见旧版 `src/PdxLauncher.Core/Mods/PdxModsClient.cs:7`、`:542`，`src/PdxLauncher.Core/PdxSdk/PdxSdkHost.cs:277`，`src/PdxLauncher.App/Services/WorkshopSubscriptionService.cs:140`。
- **本机旧版 SDK 可读取且可继续研究，分发未获证实。** 四个 DLL 全部存在，哈希与旧版随仓说明一致，反编译参考标记 SDK `1.31.0`、revision `2c0757536`。这里的版本是参考源码和同哈希文件对应的版本，不是本次运行 SDK 读取的值。没有找到可供再分发的 Paradox 许可证，旧版随仓 README 明示“没有公开文档与授权条款”“分发前请自行评估合规性”；旧版项目自己的 MIT `LICENSE` 不等于 SDK 授权。按计划阶段一不打包，不将“可本机研究”记成“已获分发许可”。参见 `G:\Work\paradox启动器\sdk\pdx\README.md:26`、`docs\PDX-SDK\PDX.SDK\PDX\SDK\SDKVersion.cs:3`。
- **SDK 接口有加密下载和云同步能力，但不等于各游戏已验收。** 反编译契约有 `Subscribe`、`Unsubscribe`、`SetLoadOrder`、`Enable/Disable`、`SyncPlayset`、`GetSyncConflicts` 等调用。这是 SDK 的统一能力面；是否适用于某个游戏、平台或版本，仍需逐款授权实测。特别是本次没有验证下载、PGP 验签、更新或重试，也没有验证“禁用但仍属于播放集”等状态读回。

## 本机 SDK 组件、会话和运行条件

目录为旧版仓库 `G:\Work\paradox启动器\sdk\pdx\`，为只读核验对象。当前 Rust 工作树没有同路径 `sdk/` 目录；必须区分“旧版机器上有二进制”和“Rust 侧已集成”。

| 组件 | 已观测文件事实 | 代码或说明证据 |
| --- | --- | --- |
| `PDX.SDK.dll` | 1,087,488 字节；SHA-256 `3EDCDD4A11A1A36A36C03C26C8C70AEBF8BCC7491240AFE63A0490C2FE2C8724` | 主程序集；`SDKVersion.cs:3` 标 `1.31.0`、revision `2c0757536`、BuildTime `2025-02-04T07:18:10Z UTC` |
| `PDX.SDK.Contracts.dll` | 117,760 字节；SHA-256 `BE64307B066CBA449BE1CBD7ABED269E55D21778FE644CE2D536E51D9EF17FCC` | `IModsService.cs:11` 是订阅、排序、同步的公开契约 |
| `PDX.SDK.Network.dll` | 30,208 字节；SHA-256 `69DC55B8BB9D6996C162AE9890DABD76669C052A245AF1826EEE012536057749` | HTTP/传输层；旧版 README 将其列为运行时依赖 |
| `External.dll` | 75,264 字节；SHA-256 `717AB6ADE1581732C7F872CB787E4ED2A5463B61F868E9E2D60860B84B2A527A` | 旧版 README 将其列为主程序集同目录依赖；其具体用途未核实 |

- **来源与文件时间。** 旧版 `sdk/pdx/README.md:17` 记载这四个 DLL 取自本机 Skyve CS-II；本次旧版副本的文件时间均为 `2026-11-24 17:40:55`，文件版本均为 `0.0.0.0`。旧版 README 中还记有采集时的时间 `2025-05-11 20:10:58`。这些时间仅说明本地来源，不能证明 Paradox 正式分发许可。`D:\app\Skyve CS-II` 在本机不存在，无法与安装源再比对。
- **目标框架与加载事实。** 旧版 Core 的项目目标是 `net11.0`，直接通过 `<Reference>` 引用这四个 DLL；旧版 `sdk/pdx/README.md:21` 说 SDK 为 `net48`，并记载 `net11.0` 探针执行过 `Context.Create(Platform.Windows, "cities_skylines_2", new Config())`。这是旧版代码和说明中的验证记录，本次没有编译或运行探针，不能包装成 Rust 成功启动 SDK。本机 `dotnet --list-runtimes` 可见 .NET Core/WindowsDesktop 6、8、10、11；未运行 `dotnet --info` 核查 .NET Framework 注册项，因此“本机 .NET Framework 4.8 可用”仍是未证实项。
- **运行条件和缺件后果。** 反编译的 `PdxSdkHost.EnsureStartedAsync` 先镜像会话，再建 Windows Context 并调用 `Account.Startup`；Host `ShutdownAsync` 调用 `context.Shutdown()`。旧版说明静态依赖只有同目录运行时组件，不依赖 NuGet，但本次未独立验证全部本机依赖解析。Timeout、进程退出与异常恢复逻辑在 Rust 中尚不存在，旧版 Host 仅见取消令牌、异常包装和锁；不能据此宣称“后台进程可关闭并重启且 Steam 不受影响”。旧版实际是进程内 .NET Host，单项 .NET 宿主进程设计属于待实施内容。证据：旧版 `PdxSdkHost.cs:113`、`:350`、`sdk/pdx/README.md:20`。
- **SDK 状态目录。** 旧版按 `<dataRoot>\pdxsdk\<userId>`（匿名时为 `anonymous`）布局，`Mods.RootPath` 指向游戏的数据根 `.cache\Mods`，不是安装根目录。`config.Mods.RootPath` 从选项设置，Ecosystem 为 Steam、UserIdType 为 Steam、目标环境为 Live。通用 GameDataDir 在 Rust 从 `launcher-settings.json` 的 `gameDataPath` 解析，`modPath` 缺省为 `<gameDataDir>\mod`。但这不能推出每个游戏都使用 CS2 的 `.cache\Mods`：当前 Rust SDK 适配只明确了 CS2 的路径约定，其余游戏必须逐款核对实际选项与 games SDK namespace。证据：`src/games/mod.rs:335`、`:404`，旧版 `PdxSdkOptions.cs:30`、`PdxSdkHost.cs:81`、`WorkshopSubscriptionService.cs:235`。
- **会话文件。** 反编译 `FileIO.cs:35` 将状态缓存定位到 `database.json`，`CachedData.cs:8` 含 `SessionToken`、`RefreshToken`、`TrustLevel`、`Namespace`、`UserId`、`LoggedIn`。旧版 `PdxSdkSessionBridge.cs:41` 明文写入这些字段（并含 `ViewedDocuments`），通过临时文件替换，登出/切换时移除；旧版自己的订阅会话据 `PdxSessionStore.cs:15` 用 DPAPI 保护。本次只读了这些实现，没有打开或改动真实会话、未检查其 ACL、未验证崩溃清理或异常恢复。明文镜像与 DPAPI 主副本应分开验收；旧版 Host 的 `LoginAsync(email, password)`、`LogoutAsync` 提供会话操作入口，续期和切换隔离的完整行为未测。
- **下载与验签。** 反编译的订阅服务有 `MarkAsSubscribed`、下载、启用、持久化流程，下载/补丁仓库代码有 PGP KeyRing/验证实现；Rust 尚未消费这些事件或结果。不能从“实现里调用了 Verify”推出已通过 CS2 真实订阅、文件签名正确、已能离线重试或已更新。证据：旧版 `docs/PDX-SDK/README.md` 覆盖范围；`docs/PDX-SDK/PDX.SDK/PDX/SDK/Internal/Service/Mods/ModsSubscriptionService.cs:133`，`Internal/Platypatch/RepoPgpContext.cs`。

## Rust 游戏库逐款核对

来源：`src/games/mod.rs:37` 的 `DISPLAY_NAMES`、`:92` 的 `KNOWN_STEAM_APPS`，以及 `src/workshop/catalog_data.rs:2788` 起独立的 Steam 工坊表。**这些是目录键，不是官方 Paradox Mods namespace 的逐款证明。** Rust 的 `known_games()` 是静态目录，发现安装时由 `launcher-settings.json` 取实际 gameId；当前电脑未发现真实安装集合，故不把下列条目说成已安装。Steam App ID 缺失于 Rust 表不等于游戏没有 Steam，表里也没有足以证明独立的安装渠道或平台密度的字段。

匿名探测：`POST https://api.paradox-interactive.com/mods`，正文与旧版 `PdxModsClient.SearchAsync` 的 `gameNames: [id], states: ["published"], sortBy: "popularity", orderBy: "desc", pageSize: 1, page: 0` 一致，不携带认证。`total` 是接口报告的目录命中数，非本机已安装数。单页返回已成功看过 `totalCount=27393` 与首项 `modId=74417`；详情 `GET /mods?modId=74417&os=windows&arch=x64` 返回 HTTP 200 且有 `result, modDetail`。未认证的 `GET /mods/sets/list/cities_skylines_2?includeShared=false` 返回 HTTP 401 `not-authorized`，故云端播放集内容没有读取。

| Rust gameId / 展示名 | Rust Steam App ID | 旧版工坊事实表 | 官方匿名目录命中 `total` | 路径、加载与平台证据等级 |
| --- | --- | --- | ---: | --- |
| `ck3` Crusader Kings III | 1158310 | 有 Steam 工坊 | 12511 | 完整适配、通用 Mod 目录和加载文件规则见 Rust；旧版同键也列有工坊。无 Paradox 专属路径或 SDK namespace 实测 |
| `victoria3` Victoria 3 | 529340 | 有 Steam 工坊 | 2723 | 同上；旧版 `GamePathRules.cs:26` 特别注明 Mod 路径不能含非 ASCII。无 Paradox 实测 |
| `stellaris` Stellaris | 281990 | 有 Steam 工坊 | 10092 | 通用 Mod 发现与加载文件规则；无 Paradox 实测 |
| `eu4` Europa Universalis IV | 236850 | 有 Steam 工坊 | 7712 | 通用 Mod 发现与加载文件规则；无 Paradox 实测 |
| `eu5` Europa Universalis V | 3450310 | 有 Steam 工坊 | 0 | Rust 专用 `playsets.json` 格式；旧版 `InstallSignatureDetector.cs` 从 `binaries/eu5.exe` 推断安装，数据模板是文档目录 `Paradox Interactive/Europa Universalis V`。零个公开命中；不能由此判不支持 |
| `hoi4` Hearts of Iron IV | 394360 | 有 Steam 工坊 | 31495 | 通用 Mod 发现与加载文件规则；无 Paradox 实测 |
| `imperator_rome` Imperator: Rome | 859580 | 有 Steam 工坊 | 504 | 通用 Mod 发现与加载文件规则；无 Paradox 实测 |
| `cities_skylines_2` Cities: Skylines II | 949230 | 无 Steam 工坊，走 Paradox Mods | 27393 | Rust 有专用 `.cache/Mods/pdx_mods/<id>_<version>`、`pdx_mods_cache.json`、`.metadata/metadata.json`、`playset_config.json` 扫描/加载规则。旧版有 `cities_skylines_2` 的 SDK options 和探针记载；仍没有本次 Rust 链接 SDK、订阅、下载、启动加载或云同步实测 |
| `cities_skylines` Cities: Skylines（别名 `cities_v2`） | 255710；另有旧版工坊表 CS1 | 有 Steam 工坊 | 正名 115；别名 0 | Rust `cities1` 专用原生 CGSF 适配，非 Paradox 通用播放集；旧版 `SteamWorkshopGames.cs` 把 `cities_v2` 折为正名。匿名目录正名有命中，不能证明 Paradox Mods 是 CS1 的适用来源 |
| `millenia` Millennia | 1981410（Rust Steam 表） | 有 Steam 工坊 | 0 | 通用本地适配；旧版工坊事实表工坊 appId 未注明，Rust 工坊表是 1268590，两处目录数值不一致，需逐款核实 Steam appId；无 Paradox 实测 |
| `aow4` Age of Wonders 4 | 1669000 | 有 Steam 工坊 | 818 | 通用本地适配；无 Paradox 实测 |
| `aow_planetfall` Age of Wonders: Planetfall | 718850 | 有 Steam 工坊 | 129 | 通用本地适配；旧版工坊表标注的 appId 是 524220，与 Rust 工坊表 718850 不一致。无 Paradox 实测 |
| `prison_architect_pc_console` Prison Architect | 233450 | 别名 `prison_architect` 也标有 Steam 工坊 | 长键 0；短键 0 | Rust 仅启动；旧版记为不读通用加载文件、Mod 走 `gameDataDir/mods/<name>/manifest.txt`。无 Paradox 实测 |
| `surviving_mars` Surviving Mars | 464920 | 有 Steam 工坊 | 1276 | Rust 未适配播放集/DLC 管理；仍可启动。无 Paradox 实测 |
| `surviving_the_aftermath` Surviving the Aftermath | 未列入 | 别名 `surviving_aftermath` 有 Steam 工坊 | 长键 0；短键 20 | 未适配；两个目录键的命中需用实际官方 namespace 验证，不能混为已确认支持 |
| `battletech` BattleTech | 637090（Rust Steam 表） | 有 Steam 工坊，表内标注 637090 | 0 | 未适配。无 Paradox 实测 |
| `stardeus` Stardeus | 1380910 | 有 Steam 工坊 | 0 | 未适配；无 Paradox 实测 |
| `across_the_obelisk` Across the Obelisk | 未列入 | 有 Steam 工坊 | 0 | 未适配；无 Paradox 实测 |
| `star_trek_infinite` Star Trek: Infinite（别名 `infinite`） | 1281630 | 别名 `infinite` 有 Steam 工坊 | 正键 0；别名 62 | Rust 未适配。旧版工坊表注释为 2473900，与 Rust 表 1281630 不一致；62 条只证明别名有公开返回 |
| `the_lamplighters_league` The Lamplighters League | 未列入 | 有 Steam 工坊 | 0 | 未适配；无 Paradox 实测 |
| `empire_of_sin` Empire of Sin | 1389490（Rust 表） | 有 Steam 工坊 | 38 | Rust 未适配；旧版工坊表注释为 604230，与 Rust 目录不同。无 Paradox 实测 |
| `foundry` Foundry | 1385250（Rust 表） | 有 Steam 工坊，表内标注 983870 | 0 | Rust 未适配；未适配 Steam appId 存在差异，Rust 工坊表使用 983870。无 Paradox 实测 |
| `moto_gp` MotoGP | 未列入 | 无 Steam 工坊 | 0 | Rust 未适配。没有已确认的 Paradox namespace，不能因旧版默认显示 Paradox Mods 就认定云端支持 |
| `pillars_of_eternity` Pillars of Eternity | 未列入 | 无 Steam 工坊 | 0 | 未适配；无 Paradox 实测 |
| `tyranny` Tyranny | 未列入 | 无 Steam 工坊 | 0 | 未适配；无 Paradox 实测 |
| `magicka2` Magicka 2 | 未列入 | 无 Steam 工坊 | 0 | 未适配；无 Paradox 实测 |
| `steel_division` Steel Division | 未列入 | 无 Steam 工坊 | 0 | 未适配；无 Paradox 实测 |
| `ck2` Crusader Kings II | 未列入 | 有 Steam 工坊；事实表注释 203770 | 0 | Rust 未适配；名称有重复旧条目。无 Paradox 实测 |
| `eu3` Europa Universalis III | 未列入 | 无 Steam 工坊 | 0 | 未适配；无 Paradox 实测 |
| `hoi3` Hearts of Iron III | 未列入 | 无 Steam 工坊 | 0 | 未适配；无 Paradox 实测 |
| `victoria2` Victoria II | 未列入 | 无 Steam 工坊 | 0 | 未适配；无 Paradox 实测 |
| `surviving_mars_relaunched` Surviving Mars: Relaunched | 未列入 | 有 Steam 工坊 | 312 | Rust 未适配；Rust 工坊表另有 `3215050`，没有足够的 namespace 一致性证据 |
| `prison_architect` Prison Architect 别名 | 未列入 | 有 Steam 工坊 | 0 | 与 `prison_architect_pc_console` 重名展示，不能当作另一款游戏；零命中不能判无 Paradox 支持 |
| `infinite` Star Trek: Infinite 别名；`surviving_aftermath`、`cities_v2` | 未列入，按正名归一 | 别名在旧版表存在 | 62、20、0 | 别名的返回数只说明目录键可检索。正式接入前必须核对官方 namespace；不能按名称猜测或复用不同游戏支持结论 |

以上列完了 `known_games()` 的全部唯一展示条目和旧版工坊识别别名。`aow_planetfall`、`surviving_the_aftermath` 等虽未列 Rust Steam 表，但仍有 Steam 工坊数据；现实安装的 `app_id` 由 Steam manifest 提供。旧版 `SteamWorkshopGames` 不是 Rust 已支持范围的证明。

**路径与加载格式说明。** Rust `GameInstallation{install_root, user_data_dir, mod_path, format_version}` 的布局来自安装清单：用户数据目录取 `gameDataPath`，没有则使用安装根目录；Mod 目录取 `modPath`，否则 `<userDataDir>/mod`。`src/games/loadfile.rs:60` 的规则是：CS2 用 `playset_config.json`；EU5 或 `formatVersion=2` 用 `playsets.json`；其余按版本用 `content_load.json`（1、1.1）或 `dlc_load.json`（0）。本地 `.metadata/metadata.json` 和旧式 `.mod` 的描述字段可发现，但只有路径下的文件才算已安装。旧版对 Victoria 3 的 ASCII 路径限制有单独规则；CS1 的 Colossal Mods Domain、Prison Architect 的 `manifest.txt` 与 Hoi4/CK3 等的启动加载不能一概而论。文件存在、启用标志、游戏真正读入三者不是同一个证据；本次只核对了规则，没有逐款运行启动来证实加载。

## 浏览、搜索、筛选、详情与来源

- **匿名浏览有代码和只读 HTTP 证据。** 旧版 `PdxModsClient.cs:88` 发 `POST /mods`，字段有 `gameNames`、`sortBy`、`orderBy`、`pageSize`、`page`、`states`，关键词使用 `searchQuery`；详情 `PdxModsClient.cs:158` 用 `GET /mods?modId=...&os=windows&arch=x64` 并解析作者、版本、图片、依赖和更新信息。本次实际成功读取 CS2 单页和 `74417` 详情。未验证离线缓存的时间标记、旧请求乱序隔离、连续切游戏、相同数字 ID 跨平台隔离。Rust 目前无 Paradox 在线浏览实现。
- **可使用能力不要被夸大。** 旧版客户端声明 `sortBy` 有 `created / displayName / popularity / rating / updated / best / activationOrder`，限制 `pageSize` 不超过 200；旧版 UI 资料写明 PDX Mods 的常用排序有三档、没有 Steam 工坊的合集与标签/DLC 筛选维度。旧报告中的服务端白名单不是 Rust 已实现筛选。公开响应中能见到 `enabled=false`、作者、标签等字段；`enabled` 作为搜索响应并非本地文件存在或当前播放集中的启用状态。旧版注释包含更早的实测日期和数量；本次仅把匿名 HTTP 200 与单项目录命中作为自己的证据，不对旧注释的全部数量作二次认证。
- **双平台切换尚无产品实现。** 旧版 `WorkshopPage.xaml.cs:16` 明确按当前游戏二选一显示，`SteamWorkshopGames` 固定“有 Steam 工坊/无 Steam 工坊”。该表可帮助识别旧版事实，却不是“所有支持 Paradox Mods 的游戏可切换起来源”的依据。当前 Rust 只有 Steam 页和本地播放集；按本阶段公开目录命中只能形成候选清单，不能证明 CS2 之外均支持 Paradox Mods，更不能推导双平台版本数量、别名的平台合并或跨平台 ID。

## 订阅、下载、排序与云同步的能力证据

1. **账号与会话：** 已有源码定义 Startup/Login/Logout、持久会话、SDK 状态目录与明文镜像；实际 DPAPI、有效登录、续期、切换账号无写入、退出清理、日志脱敏均未实测。阶段二未开始。
2. **订阅与下载：** 旧版契约提供按指定 `playsetId` 的 `Subscribe(modId, playsetId, version)`、`Unsubscribe(modId, playsetId)`；反编译订阅流程有服务端登记、下载、启用。旧版 Host 核验订阅返回成功标志和每个 Mod 的 `IsSubscribed`，但它的返回类型没有向调用方暴露进度、量级、依赖或失败项。Rust 无队列、目标确认、断网/磁盘不足/版本不存在分类、只重试失败项或重启核对。没有在线订阅或本地落盘的本次证据。未确认旧版对“已订阅仅缺文件”的修复策略，因此不得说已有去重修复。
3. **批量与排序：** 契约 `IModsService.cs:89` 有单订阅、`:93` 有批量订阅，`:25` 有启用、`:15` 有禁用、`:65` 有依赖查询、`:123` 有播放集/成员列表、`:125` 可 `includeOnline`、`:63` 有冲突查询、`:89` 有同步。`:326` 的 `SetLoadOrder(List<ModLoadOrder>, playsetId)` 和 `:336` 的 `ResetLoadOrder` 表明 SDK 有显式改排序接口；`:81` 的 `SyncPlayset(playsetId, SyncDirection)` 针对一个播放集。`ModsService.cs:629` 的实现在写本地前调用后端并合并结果。旧版 `PdxSdkHost` 只接入激活集读取、成员存在性查询、订阅、退订、登录/登出/关闭，**没有调用排序、启用、批量、云同步或冲突接口**，也没有混合来源归并算法。因此“SDK 提供接口”有代码证据，“已能安全写回混排顺序/处理冲突”未证实。
4. **云同步与冲突：** 代码存在 `GetSyncConflicts`、`SyncPlayset`、`Upstream/Downstream/Default` 与 `PlaysetSyncConflict` 数据模型，可在阶段五实现时使用；当前既没有 Rust 调用，也没有向真实账号或复制的播放集做单边变更、冲突暂停、保留本地/云端、重试旧快照或重复同步的实测。匿名播放集请求的 401 只证明该端点需要授权，不能替代上述试验。所有此类行为只能列为代码证据或未测；“Steam、Paradox Mods、手动条目可混排”目前是产品目标和本地数据结构可容纳来源，并未端到端达成。

## 阶段一验收判定与待办缺口

| 验收要点 | 当前状态 | 证据或缺口 |
| --- | --- | --- |
| 每款 Rust 目录游戏有能力记录和证据出处 | 目录级已核查；平台能力部分未证实 | 本表逐条标了 Steam 工坊、匿名目录命中、路径/加载规则或旧版限制；未发现可用安装清单时没有逐款真实路径、SDK namespace、安装渠道平台数或云端支持结论 |
| 启动、读取目录、关闭并重启 SDK | 旧版加载记载；本次未测 | 旧版 README 记有 net11 Context.Create；本机 DLL 与版本可读取。没有 Rust 后台进程、连接、读目录、关闭重启或退出恢复测试 |
| 缺件/超时/退出时界面可恢复，Steam 仍可用 | 未实现、未测 | Rust 无 SDK 客户端和恢复状态机；本阶段不能宣称通过 |
| 未获分发许可前不打包 | 已遵守 | 旧版集成目录只读；Rust 没有加入或打包 DLL。未找到明确再分发授权；后续正式分发前需确认合规依据 |
| 无法接入时继续独立工作 | 阶段一独立核验完成，阶段三以上未实施 | 只有能力文档和匿名探测，不能把清单写成在线功能完成 |

**建议的下一步（不属于本阶段已执行变更）。** 取得明确授权和隔离的测试 SDK 状态根后，先用 CS2 的独立测试数据副本最少验证一次创建/关闭/重启连接和目录响应，不登录、不写云端；随后在获授权的测试账号和新建独立播放集中，逐款核对官方 namespace、SDK 选项、真实目标及下载/状态读回。每次登录、订阅、下载、退订或游戏启动前留存隔离快照，分别记录云端与磁盘结果，再按功能更新 `docs/acceptance/FEATURE-MATRIX.md`。目前没有任何一款游戏的 Paradox Mods 登录、在线订阅、下载、更新、混排或加载授权验收通过。

## 复核入口

- 本次新增文件是唯一编辑的本仓库文件；没有对旧版启动器写入，没有运行其测试或修改真实数据。匿名请求只发送公开读取参数。
- Rust：`src/games/mod.rs:37`（目录、Steam ID）、`src/games/mod.rs:335`（路径）、`src/games/loadfile.rs:60`（加载格式）、`src/mods/mod.rs:647`（CS2 已下载目录扫描）、`src/contracts/mod.rs:82`（当前能力表）、`src/workshop/catalog_data.rs:2788`（Steam 工坊事实表）。
- 旧版：`sdk/pdx/README.md`、`docs/PDX-SDK/PDX.SDK/PDX/SDK/SDKVersion.cs`、`src/PdxLauncher.Core/Mods/PdxModsClient.cs`、`src/PdxLauncher.Core/PdxSdk/PdxSdkHost.cs`、`src/PdxLauncher.Core/PdxSdk/PdxSdkSessionBridge.cs`、`src/PdxLauncher.Core/PdxSdk/PdxSdkOptions.cs`、`src/PdxLauncher.App/Services/WorkshopSubscriptionService.cs`、`src/PdxLauncher.App/Views/WorkshopPage.xaml.cs`、`docs/PDX-SDK/PDX.SDK.Contracts/PDX/SDK/Contracts/Service/Mods/IModsService.cs`。
