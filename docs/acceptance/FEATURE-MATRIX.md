# PdxNext-Rust 全功能验收矩阵

计时起点：2026-12-18 03:49（Asia/Hong_Kong）。基线：`旧 WinUI 仓库` @ `bf01e13f62cc70bd2c10e77f84d3f08729a8e96f`（1.4.10）。

状态口径：

- `PASS`：本轮有可复现测试、隔离写入或实机只读/可逆写入证据。
- `PARTIAL`：核心实现与本地路径可用，但真实服务、部分游戏或完整 UI 路径仍缺。
- `FAIL`：本轮实现后验证失败且未修好。
- `NOT_RUN`：入口或实现存在，但本轮受环境、权限或采集口径限制未验证。
- `NOT_IMPLEMENTED`：明确没有实现，或按设计拒绝伪报成功。

所有证据以 `ACCEPTANCE.md` 与 `evidence/` 下 JSON、日志、截图为准。本矩阵不把 fixture、demo 或只读扫描夸大为完整产品交付。

## 总览结论

- 可运行产品、真实游戏发现、播放集与 Mod 核心读写、三页紧凑 UI、工坊与 Mod 创作本地 UI、安装器与 MCP 本地授权均已有实现和本轮证据。
- 真实用户配置写入仅做 HOI4 可逆验证：写入生效且新服务、新扫描能读回，随后逐字节恢复；不等同于游戏内加载验证。
- Steamworks 真实订阅和发布、Paradox 真实账号与下载、游戏内验证及帧级性能对照的缺口继续列在矩阵内。
- 最新全量测试见 `evidence/logs/test/integration-test-final.log` 与 `evidence/logs/test/integration-test-3.log`，全绿；4 个真实机探针按设计 `ignored`，由独立脚本运行并记录证据。

## 用户工作流矩阵

| ID | 工作流 / 操作 | Rust 入口 | 结果 | 证据与限制 |
| --- | --- | --- | --- | --- |
| LIB-01 | 扫描 Steam 注册表、全部 libraryfolders 与官方独立库 | `games::discover_games` | PASS | 7 游戏发现；`evidence/qa/real-data-probe.md`；Steam 库 4 个。 |
| LIB-02 | 解析 `launcher-settings.json` 三处位置、别名、能力、版本与缺失路径 | `games::probe_game_path`, `games::known_support` | PASS | `tests/games_playsets.rs` 覆盖三处、别名、CS1 launch-only、CS2 完整能力。 |
| LIB-03 | 游戏库封面网格 + 选中详情、支持等级、能力详情与空态 | `Route::Library`, `page_library` | PASS | `evidence/screenshots/ui-polish/baseline-library.png`、`after-library.png`、窄窗改后图；真实封面、键盘选择与能力门控。 |
| LIB-04 | 游戏库单击预览、双击/右键/键盘切换当前游戏并持久化 | `set_active_game`, `settings.selected_game_id`, `page_library` | NOT_RUN | 规范改为切换只在游戏库：单击预览不切、双击设当前并回首页、右键启动/设当前/打开目录、键盘可达。旧实测用顶栏切换器，已不符合新规范，需按新交互重测；持久化仍走 `selected_game_id`。 |
| HOME-01 | 主页首屏预览、后台校验和换图 | `home_preview`, `render_home_backdrop`, `BoundedImageCache` | PARTIAL | 2026-12-23，主页、图片缓存和更新状态 60 项测试通过。Windows 隔离目录热启动首张采样已有背景与字标，损坏新图时旧图保留。连续换图 30 次均成功，210 个采样无底色。弱网、全部缩放与性能档、真实存档变更未穷尽。见 `evidence/qa/home-startup.md`。 2026-12-25，窗口实测离线从游戏库切换三款游戏，首次换图期间保留上一张背景，再次切回 CK3 的约 400 ms 采样已显示对应背景和字标。见 `evidence/qa/home-art-speed.md`。CS2 官方缓存背景对照复测，调整前 1.5 秒仍是旧背景，调整后 1 秒采样已显示完整官方背景。随后加入游戏库预加载与首页同步呈现。Windows 对照中首次切入 CS2 约 390 ms 的采样已同时显示字标与背景，预选后约 134 ms。继续保留部分验收，详见 `docs/acceptance/HOME-ART-PERFORMANCE.md`。 |
| HOME-02 | 首页启动区移除更多菜单 | `page_home`, `home_action_layout` | PASS | 2026-12-23，宽窗点击旧按钮位置无菜单，缩到最小窗口仍居中。100% 与 200% 文字缩放布局测试通过。截图见 `evidence/screenshots/home-verified/`。 |
| LAUNCH-01 | 构建启动计划、官方/用户参数与失败提示 | `launch::build_plan`, `launch::launch` | PARTIAL | `tests/games_playsets.rs` 验证计划与无害 helper 进程；真实游戏 exe 未启动。 |
| LAUNCH-02 | 继续存档、启动前对齐活动播放集、替代 exe 与参数编辑 | `launch_active_with`, `launch::checked::run` | PARTIAL | 隔离目录和替代进程实测首页、游戏库跨游戏启动 CK3，补建 4 份注册文件后 17 项顺序一致。模拟缺两项，取消保留原配置，确认仅写 15 项，播放集仍启用 17 项。games_playsets 24 项通过，覆盖继续参数、全禁用及 Victoria 3 启动失败恢复。CK3 实机结果见 LAUNCH-03。继续按钮和参数编辑界面未测。 |
| LAUNCH-03 | 真实游戏进程交接与游戏内验证 | `launch::launch` | PARTIAL | 2026-12-23 修复版首页启动 CK3 1.21.2，播放集 1.21 的 17 项全部在游戏 debug.log 中标记 Enabled，Mounted Data 顺序逐项匹配（本地 4、工坊 13）。5 项有 supported_version 格式警告。另用本轮生成的隔离配置启动 CK3 和 Victoria 3，均按顺序挂载 2/2。EU5 日志识别 2 项，未确认全部挂载。HOI4 和群星已启动，日志未逐项证明加载，原加载文件已恢复。未验存档效果及其余游戏进程。 |
| PS-01 | 播放集创建、重命名、删除与复制 | `PlaySetService::{create,rename,delete,duplicate}` | PASS | `tests/games_playsets.rs`、`tests/ui_three_pages.rs`；删除活动集有确认与唯一活动集保护。 |
| PS-02 | 激活播放集并写 v0、v1、v1.1、CS2、EU5 加载文件 | `activate`, `games::loadfile::apply_playset` | PASS | 真实副本 6/6 读写重开；`evidence/qa/real-copy-write.json`；`tests/ui_three_pages.rs`；sentinel 保留。 |
| PS-03 | 添加/移除 Mod、启停、批量启停、搜索与多选 | `PlaySetService`, `page_playsets`（启停/排序）, `page_mod_library`（仅加入目标集） | PASS | 三页 P0 修复后批量条、勾选、搜索、键盘焦点均已接；`tests/ui_three_pages.rs` 7/7；截图 `after-playsets.png`、`after-modlibrary*.png`。方案 B 将启停收口到播放集，Mod 库加入目标集见 MOD-03。 |
| PS-04 | 手动上下移、指定序号与自动排序 | `reorder`, `move_mod`, `move_mod_to`, `auto_sort` | PARTIAL | 服务层与 UI 自动排序、上下移可用；指定序号和自动排序预览/撤销未完整实现。 |
| PS-05 | 导入与导出播放集 | `export`, `import` | PASS | `tests/games_playsets.rs`、`tests/ui_three_pages.rs`；本地 Mod 排除统计已修。 |
| PS-06 | 缺路径与非 ASCII 标注、路径修复不搬内容 | `mods::repair`, `apply_single_repair_to_descriptor` | PARTIAL | 换盘后重新扫描已登记的 Steam 库，按游戏和工坊 ID 匹配唯一目录。启动时校验并备份旧注册文件，取消缺失提示时保留原路径。群星实测切换至 Initial playset 正确显示缺失 4 项。未验证手动修复对话框及非 ASCII 全流程。 |
| PS-07 | 保存冲突、坏 JSON、替换失败保留原文件与备份 | `atomic_write`, `games::loadfile` | PASS | `tests/games_playsets.rs`；`fs_util::replace_file_windows` 修复 1175 偶发失败并连续复测。 |
| PS-08 | 多游戏切换、改名与跨游戏写入保护 | `tests/games_playsets.rs` | PASS | 十款完整支持游戏分别用模拟数据检查切换、重开与拒绝跨游戏写入。EU5 真实副本切换后只有一个激活节点。CS2 无有效活动 ID 时不再默认首项。本地记录见 `evidence/qa/playsets-20261223.md`。 |
| PS-09 | EU5 与都市：天际线 II 原生播放集首次导入 | `src/playsets/native.rs` | PASS | 独立数据根从游戏库进入播放集。EU5 显示原活动集 2/2，都市 II 两组分别为 47/53 和 0/0，无激活标记。测试覆盖只读导入、保留禁用项和重复打开不覆盖本地改名。未验证云端同步。 |
| MOD-01 | 本地 Mod 合并扫描、来源、版本、封面与警告 | `mods::scan_mods` | PASS | 真实数据 7 游戏扫描；`evidence/qa/real-data-probe.md`；`after-modlibrary.png` 显示真实缩略图与详情。 |
| MOD-02 | 打开本地目录、Steam 页面、工坊详情与安装状态 | `page_mod_library`, `workshop` | PARTIAL | 目录、工坊详情与浏览器入口已接。HOI4 隔离缓存图片在列表和详情一致，缺图回退来源图标。一代在线预览未取得，真实 Steam 下载状态未验证。 |
| MOD-FILTER-UI | Mod 库来源分段筛选与游戏库样式统一 | `shared_page::segmented_choice` | PARTIAL | 一代 85 项，工坊筛选、表头与大小单位、选中与悬停、说明换行、窄窗收起保持选中通过。Windows 150%，应用缩放 100% / 125%。HOI4 列表 ↑↓ 通过。分段键盘切换、其他系统 DPI 未测，超长名自适应行高未实现。见 evidence/qa/modlib-inventory.md。 |
| MOD-03 | 方案 B：Mod 库只做库存管理与加入目标本地播放集 | `page_mod_library`, `PlaySetService::add_mods` | PARTIAL | HOI4 隔离实测可从未激活本地集选择目标，单项加入不激活，加载文件哈希不变。停用成员与去重经单测覆盖，批量加入 UI 未实现。工坊往返位置未测。一代纯资产仅查看，代码插件可加入，未写 Skyve。见 evidence/qa/modlib-inventory.md。 |
| MOD-03-TARGET | Mod 库顶部目标播放集 | 官方 Select、Mod 库列表缓存与成员索引 | PARTIAL | HOI4 隔离实测通过鼠标及键盘切换、目标集内筛选、行与详情刷新、单项加入和 125% 字号缩放下的窄窗切换。截图中的真实 CK3 库存耗时未测。见 evidence/qa/modlib-target-playset.md。 |
| WS-01 | 工坊浏览、搜索、筛选、排序、详情与依赖 | `workshop::online::{browse,detail,comments,changelog}`, `src/ui/pages/workshop/**` | PASS | 本地扫描、缓存、六档排序、依赖树与详情；`tests/workshop_studio_ui.rs` 7/7。联机浏览、搜索、详情、依赖、评论与更新日志由 `tests/workshop_live.rs` 独立 smoke 实测通过（CS1 与 V3 在线 + 断网缓存回落）。 |
| WS-COVER-PERF | 工坊封面按显示尺寸解码 | Steam 创意工坊 → 工坊视图 | PASS（Steam 离线夹具） | Release 实测网格、紧凑和详细列表。8 页夹具第 8 页专用工作集从 154.4 MiB 降至 86.3–86.4 MiB。Paradox Mods 卡片实测 NOT_RUN。见 [验收记录](../../evidence/qa/launcher-memory.md)。 |
| WS-02 | 缓存封面与元数据、离线回落 | `workshop::load_cached_workshop_items`, `refresh_workshop_page` | PASS | 真实缓存扫描与合并；`tests/steam_workshop.rs` 13/13；curl 手动代理已接并脱敏。 |
| WS-MEM | 工坊列表封面缓存回收 | Steam 创意工坊、共享图片缓存 | PASS | Windows 调试构建用 8 页、240 张离线封面对照。512 MB 档第 8 页的专用工作集从 85.8 MiB 降到 54.3 MiB，专用提交量从 206.5 MiB 降到 147.0 MiB。切换 128 MB 档后可返回第 8 页并逐页翻回第一页，封面正常显示。Release 新版和 Paradox Mods 桌面入口未复测。见 [验收记录](../../evidence/qa/launcher-memory.md)。 |
| WS-03 | Steamworks 订阅、取消订阅与下载状态回流 | `workshop::subscription::{status,subscribe,unsubscribe}`, `--steam-host workshop_*` | PARTIAL | 短命宿主已接通 Steamworks：CS1（app 255710）实机读回 `stateBits=5`（已订阅+已安装）。真实订阅/取消订阅写入与下载状态回流**未执行**（会改用户账号状态）；V3 取接口路径已修但未复测。旧的 `workshop-actions.json` 本地队列已从代码中移除，页面直接调用 Steamworks 宿主并按读回状态显示订阅、安装、等待与下载。 |
| WS-04 | 统一下载管理、历史和失败提示 | 创意工坊 → 下载管理 | PARTIAL | 隔离实测两种平台任务、活动数量、搜索和错误重试。模拟 Steam 等待项启动后恢复。Steam 由客户端管理下载。Paradox SDK 宿主构建通过，隔离模拟下载已点验单项已下载大小、总大小、实时速度和百分比。真实 Steam 与 Paradox 下载测速及逐款回归未测。 |
| WS-04A | Paradox 下载队列控制和阶段进度 | 下载管理 | PARTIAL | 显示安装完成数量与进度、任务状态及自动重连反馈。新版构建在隔离队列模拟断网，点验全部停止中断当前传输并阻止后续任务启动，恢复后从模拟宿主已存的 5 MiB 继续并完成。SDK 宿主实测临时清理保留了版本归档，重新打开时追加数据，拒绝的续传归档可清除。真实 Paradox CDN 断网、续传和停止未测。Steam 控制由 Steam 客户端提供。 |
| WS-05 | 导入 Steam 公开合集到本地播放集 | 播放集 → 更多 → 导入 Steam 合集；Steam 创意工坊 → 目录右键 → 导入 Steam 合集 | PARTIAL | 4 项隔离测试通过。公开 CK3 合集 3862091612 实网读取 22 项。新版在空播放集页实点「更多 → 导入 Steam 合集」，独立弹窗显示链接或 ID 输入框。最终确认写入仍未实点。 |
| PDX-01 | Paradox Mods 匿名目录、详情、来源切换与缓存 | 创意工坊 | PARTIAL | 都市 II 实测单来源目录和详情，CK3 实测双来源切换、Paradox 搜索与分页、Steam 默认目录和已安装列表。缓存回落和时间单测通过，桌面断网未测。逐款目录证据见 [能力核查](PARADOX-MODS-CAPABILITIES.md)。 |
| PDX-02 | 隔离 SDK 启动、搜索、关闭与重启 | `--probe-paradox-sdk` | PASS | SDK 2.5.0 独立宿主以两个独立目录启动，均成功读取匿名目录并关闭。双 SDK 开发包另见 SDK-01。 |
| SDK-01 | 安装版与便携版内置 Steam 与 Paradox SDK | Inno 安装器、便携 ZIP、Steam 宿主、Paradox 宿主 | PARTIAL | 本地开发包的 199 项应用文件在两种交付方式均通过 SHA-256 校验。Paradox 自包含宿主报告 SDK 2.5.0 并完成都市 II 匿名目录查询和关闭。用本地 Valve 签名 DLL 运行 12 个不同的 Steam App ID，9 个初始化并完成读取，859580、203770、42960 返回初始化失败。正式 SDK 输入、干净 Windows 镜像和账号写操作未验收。 |
| SDK-02 | SDK 随完整软件更新与回滚 | 关于 → 更新，退出后更新助手 | PARTIAL | 实际便携 ZIP 更新核对了 199 项文件。隔离 Windows PowerShell 更新助手测试覆盖旧运行时清理、文件占用回退和中断后从更新记录恢复，核对旧文件、数据目录和便携标记。当前用户安装版用隔离 Inno 安装替换了一份故意损坏的 SDK，核对新包 199 项文件、安装模式和数据。便携 ZIP 下载、持久化和就绪恢复测试通过。全局安装权限提示及真实账户下的更新后操作未实测。 |
| REL-013 | v0.1.3 本地发布候选 | Windows x64，Inno 与便携 ZIP | PARTIAL | 2026-12-25，本地 SDK 开发包构建通过。Release 巡检覆盖 16 个页面，Paradox SDK 2.5.0 完成都市 II 匿名目录查询并关闭。隔离 Inno 当前用户安装和 0.1.2 → 0.1.3 便携升级均核对 199 个文件的 SHA-256，便携升级保留数据和安装模式、清除旧运行时文件。正式 SDK 输入与更新渠道待配置，正式包、每机器安装和真实账号写入待验收。见 [验收记录](../../evidence/qa/release-0.1.3.md)。 |
| PDX-02A | 登录后只读查询都市 II 云端播放集 | 播放集 → 云端播放集 → 查看差异 | PASS | SDK 2.5.0。2026-12-25 用本轮构建和隔离数据根实点，真实账号读到两组及对应数量，列表显示已有绑定，打开差异读取目标。 |
| PDX-02B | Paradox 法律文件 | 设置 → 账号 → 查看法律文件，云端播放集提示 | PARTIAL | 按账号、游戏和文件版本保存记录。58 项模块测试、宿主自测及隔离模拟提交、回查、重开和换号通过。2026-12-24 复现并修复确认最后一份文件时两条提示的无障碍节点 ID 重复导致的崩溃。模拟账号实际点击确认、关闭、重开通过。用户本人确认后，两代都市的 SDK 待确认数均为 0，修复版真实账号页复核通过。云端播放集提示入口未测。 |
| PDX-03 | 播放集缺失项预览、批量下载与重试 | 播放集 → 补齐缺失 Mod | PARTIAL | 2026-12-25 实点未绑定时选择目标和绑定确认，模拟账号显示一项修复和一项新订阅。真实账号在 150% 字体缩放下显示 39 项可修复、6 项停用跳过，全选、取消全选、单选及滚动通过。此前独立模拟宿主已覆盖创建、部分失败、重开恢复、重试及安装读回，真实账号已完成一项已订阅 Mod 的修复下载和隔离安装。真实新订阅和其他游戏安装格式未验收。见 [新版 SDK 核查](CS2-SKYVE-DOWNLOADS.md)。 |
| PDX-03A | 导出都市 II 已启用的缺失项到 Skyve | 播放集 → 补齐缺失 Mod → 导出到 Skyve | PARTIAL | 隔离构建实点导出 39 项并核对 JSON。Skyve 导入及代为下载未执行。见 [Skyve 对照](CS2-SKYVE-DOWNLOADS.md)。 |
| PDX-04 | 云端差异、绑定和应用到本地 | 播放集 → 云端播放集 → 查看差异 | PARTIAL | 2026-12-25 模拟账号实点确认查看差异不落盘，明确绑定后应用到本地，读回成员、启停和顺序。本轮用真实账号读到云端目标，真实应用与写入云端未测。现有 SDK Setter 缺少可验证的条件写入。 |
| PDX-05 | 上传本地播放集到新的 Paradox 云端集 | 都市：天际线 II → 播放集 → 选中本地播放集 → 上传到 Paradox 云端 | PARTIAL | 隔离测试覆盖预览与上传记录持久化。新版接入 SDK 宿主后，未登录实点上传按钮，侧栏显示「前往账号设置」。登录后的预览、真实云端写入、超时恢复和游戏内加载仍待验收。 |
| PDX-CLOUD-MANAGE | 管理现有私人云端播放集与导入公开分享 | 都市：天际线 II → 播放集 → 选中本地播放集 → 云端播放集 | PARTIAL | SDK 2.5.0 宿主编译通过。模拟账号实点重命名、删除确认、公开分享与按作者导入面板。删除要求输入完整名称，读取确认删除后清理绑定。导入锁定预览的公开版本。真实云端写入待验收，现有集成员覆盖仍受冲突保护限制。 |
| PDX-05 | 逐款完成订阅、下载、排序并验证游戏内加载 | 游戏库 → 创意工坊 → 播放集 | NOT_RUN | 目前只完成都市 II 已订阅 Mod 的真实下载验证。逐款订阅、排序及游戏内加载待测。 |
| STUDIO-01 | 按游戏创建本地 Mod 草稿与描述符 | `mod_studio::create_draft`, `page_mod_studio_real` | PASS | 真实创建 legacy 与 metadata 草稿；`tests/workshop_studio_ui.rs`、`tests/dlc_studio.rs`。 |
| STUDIO-02 | 编辑草稿、标签、可见性、描述与 YouTube | `save_draft`, `StudioUi` 表单 | PARTIAL | 名称、版本、支持版本、标签、描述、YouTube、可见性保存回读可用；多语言、附件和截图完整编辑未实现。 |
| STUDIO-03 | 绑定工坊条目与发布字段预览 | `bind_workshop_id`, `preview_publish` | PASS | 本地 sidecar 绑定与发布载荷预览可用；`tests/workshop_studio_ui.rs`。 |
| STUDIO-04 | 打包与真实发布 | `package_draft`, `mod_studio::publish::{build_request,publish_draft_to_steam}` | PARTIAL | ZIP 打包到 data root/exports 可用；真实 Steam 发布已接通 `--steam-host workshop_publish` 短命宿主（CreateItem → StartItemUpdate → 元数据 → SubmitItemUpdate → 多语言二次提交），创作页带二次确认后调用，成功后回写本地工坊 ID。**实机发布未执行**：需要明确授权的测试条目，回归用例只覆盖载荷构建、拒绝路径与宿主失败回报。 |
| STUDIO-05 | Paradox Mods 首次发布与更新 | Mod 创作 → 选中草稿 → 底栏「发布…」→ Paradox Mods | PARTIAL | 7 项契约测试通过，覆盖媒体、依赖、更新日志、预检与设置落盘。SDK 2.5.0 宿主构建通过。新版实点 CK3 草稿底栏「发布…」，平台选择弹窗显示两个选项。真实发布与线上读回待验收。 |
| DLC-01 | 本地 DLC 扫描与元数据 | `dlc::scan_dlc` | PASS | 真实 DLC 26、8、31、18 等计数见真实数据探针；`tests/dlc_studio.rs`。封面与联网简介未完整实现。 |
| DLC-02 | 已拥有、未拥有、未知与 Steam 离线表现 | `DlcEntry` | PARTIAL | DLC 页进入和刷新时通过短命 Steamworks 宿主核验当前账号授权。CK3 实机读回 38 条 DLC 授权，隔离窗口显示「Steam 在线授权已确认」。离线和账号切换已覆盖部分单元测试，界面待复测。 |
| DLC-03 | DLC 开关并同步加载文件、重开读回 | `dlc::set_dlc_enabled` | PASS | 真实数据副本中 CK3、V3、Stellaris、HOI4 通过；`evidence/qa/real-copy-write.json`。 |
| DLC-04 | DLC 补丁应用与恢复 | `dlc::apply_patch`, `apply_patch_confirmed`, `restore_patch`, `patch_status` | PASS（fixture，真实副本待测） | 状态区分原版/未验证原版/已应用/第三方补丁/Steam 覆盖；未知原版与应用均需确认；原子备份目标游戏自己的 DLL、拒绝覆盖第三方 ini、恢复原字节；`src/dlc/patch.rs` 3/3、`tests/dlc_studio.rs` 2/2。页面已接官方 AlertDialog、忙碌态与结果提示；真实游戏内加载未执行。 |
| DLC-REFRESH | 通过 DLC 页右键重新读取清单 | `Route::Dlc`, `refresh_dlc_page` | PASS | Windows 隔离数据根实测 CK3 封面和筛选无结果的空白区域均能打开菜单。点击「刷新 DLC」后进入读取状态，回到 26 项并保留「未拥有」筛选。读取期间菜单项禁用。见 [右键菜单与刷新结果](../../evidence/screenshots/dlc-context-refresh/)。 |
| DLC-TOOLBAR | DLC 页搜索、带数量的所有权筛选与授权状态 | `Route::Dlc` | PASS | Windows 隔离构建实测 CK3。宽窗单行，窄窗授权状态换行，中文 100% / 125% 和英文 200% 下筛选完整可见。搜索 Royal 仅显示 The Royal Court，筛选仍显示 26 / 26 / 0 / 0。右键刷新显示读取状态，完成后保留搜索词和当前筛选。见 [DLC 顶栏验收](../../evidence/screenshots/dlc-toolbar/)。 |
| SAVE-01 | 按游戏定位存档并两段式摘要 | `saves::scan_saves`, `saves::container` | PASS | 真实数据探针覆盖多游戏存档；`tests/saves_achievements_crash.rs` 覆盖容器解析。 |
| SAVE-02 | 存档备份到独立 data root 与配额提示 | `saves::backup` | PASS | `tests/saves_achievements_crash.rs`；UI 双栏备份页。 |
| SAVE-03 | 恢复副本、移入回收区、清理旧与孤儿备份 | `saves::{restore,trash,cleanup}` | PASS | `tests/saves_achievements_crash.rs`；UI 有动作。 |
| SAVE-04 | 继续游戏与恢复后启动 | `launch_active_with(true)`, Home 继续按钮 | PARTIAL | 继续按钮传 `--continuelastsave` 并连接保存状态；真实继续游戏内验证 NOT_RUN。 |
| SAVE-05 | 存档排序工具栏与右键菜单 | `saves::render`, `saves::interactions` | PARTIAL | 2026-12-25，Windows 隔离数据根下从侧栏进入 CK3 存档，验证宽窄布局、鼠标与键盘排序、Esc、整行和空态右键、更多、刷新与 F5、清除搜索、复制名称和备份路径、备份、清理临时文件和取消永久删除。存档页单测 18 项通过。打开目录的资源管理器结果、恢复与移入回收站的执行未验证。截图见 `evidence/screenshots/saves-page-menu.png` 与 `evidence/screenshots/saves-row-menu.png`。 |
| SAVE-CLOUD | Steam Cloud 客户端缓存、开关与索引 | 存档 → 检查 Steam Cloud 状态 | PARTIAL | 只读当前账号和 AppID 的本地缓存，显式检查通过短命 Steamworks 宿主读取账号开关、游戏开关与文件索引。CK3 隔离窗口实点后显示账号和游戏开关均开启，以及客户端文件索引数量。已接入基于 Steam `logs/cloud_log.txt` / `cloud_log.previous.txt` 的最近同步结果与冲突记录（区分同步完成、无需下载、发现同步冲突、需要同步结果未确认，含 `saved to` 与 `empty vector, deleting` 账号归属校验及 Windows CRLF 修复），`saves::steam_cloud` 8 项单测通过；隔离窗口用 CK3 冲突日志夹具实测显示警告栏「最近可核实的 Steam 日志 · 发现同步冲突 · 2026-12-25 08:32:55」，见 [冲突提示截图](../../evidence/screenshots/saves-steam-cloud-conflict.png)。同步完成/无需下载/未确认桌面实测及真实账号冲突复测待补。 |
| ACH-01 | 本地化成就名、描述与图标 | `achievements::load_achievements` | PASS | 真实本地化 218、298、226、152 等；`tests/saves_achievements_crash.rs`。 |
| ACH-02 | 解锁状态、时间、全球比例、筛选搜索 | `achievements::steamworks`, `achievements::steam_cache` | PASS | 短命宿主进程实机读回真实 Steam 客户端数据：CS1 135/22、V3 152/27、CK3 218/55，含解锁时间与全球比例，缓存路径一致；`tests/achievements_steam.rs`（真实数据为 `#[ignore]` 独立 smoke）+ fixture 单测。页面级 GUI 交互未实测（无可交互桌面）。 |
| CRASH-01 | 日志定位、候选 Mod 关联与多候选证据 | `crash::analyze_crashes` | PARTIAL | 真实日志扫描与候选发现可用，`tests/saves_achievements_crash.rs`；候选跳转和事件日志未实现。 |
| DIAG-01 | 日志、缓存、网络、启动耗时与脱敏报告 | `diagnostics::collect` | PASS | `tests/diagnostics.rs`；`evidence/qa/settings-mcp-diagnostics.json`；UI `evidence/screenshots/history/v3/v3-diagnostics.png`。实时性能和缓存清理未实现。 |
| DIAG-MEM | 启动器专用工作集与进程内存详情 | 诊断 → 性能与缓存 → 启动器 | PASS | Release 实测同一 PID。图表读专用工作集，详情另列总工作集与专用提交量。见 [验收记录](../../evidence/qa/launcher-memory.md)。 |
| SET-01 | 语言、紧凑列表、代理与更新日志等 UI | `settings::{load,save}`, `Route::Settings` | PARTIAL | 常用开关与代理地址保存可用；主题、背景、翻译等大量字段仍只读或部分无消费者。 |
| SET-02 | 持久化与凭据脱敏 | `SettingsStore`, `effective_proxy` | PASS | `tests/settings_mcp_diagnostics.rs`、`tests/runtime_integration_fixes.rs`；代理透传并脱敏。 |
| SET-MEM | 缓存预算及降档回收 | 设置 → 性能与动效 → 缓存预算 | PASS | Release 工坊夹具实测 512 → 128 档，受管缓存从 97.3 MiB 降到 31.8 MiB。返回工坊第 8 页仍可用。见 [验收记录](../../evidence/qa/launcher-memory.md)。 |
| ACC-01 | Steam 状态、Paradox 登录与本地会话 | 设置 → 账号 | PARTIAL | Paradox 登录、续期、切换与本地退出已接入。使用模拟账号响应验证 DPAPI 恢复、过期阻断、退出与旧租约失效。待授权账号验证服务端登录、续期与撤销。 |
| MCP-01 | 客户端配置、密钥管理、只读与读写模式 | `mcp`, `pdxnext-mcp` | PASS | `evidence/qa/mcp-smoke.json`；错误密钥、禁用、审计、明文密钥不外泄。 |
| MCP-02 | 工具清单、授权拒绝与调用记录 | `handle_request` | PASS | 9 只读、22 授权工具、白名单写、审计落盘；每密钥能力和有效期未实现。 |
| UPD-01 | Windows x64 Release、每用户、自选目录、卸载保留数据 | `installer/inno/PdxNext.iss`, `xtask/src/package.rs` | PARTIAL | Inno 每用户安装静态 manifest=asInvoker；2026-12-20 修复隔离编译宏后，ISCC 静态编译 PASS，隔离脚本默认模式测试构建编译 PASS（`evidence/qa/inno-isolated-lifecycle.json`，仅 isolated-compile，未执行安装器）。**真实安装/升级/卸载/每机器 UAC 未实测（NOT_RUN）**，不记 PASS。 |
| UPD-02 | 更新清单、SHA-256 与隔离测试更新 | `updates::{check,verify,stage_update,prepare_staged,stage_update_recorded}`, `src/updates/install.ps1` | PARTIAL | Cargo 全量回归、清单与暂存校验、隔离安装助手 7 项回滚场景已通过。安装版和便携版的本地 SDK 更新验证见 SDK-02。每机器 UAC、正式 SDK 输入及正式更新渠道待验收。 |
| UI-01 | 完整导航、真实页面、空态、加载与错误 | `src/ui/**` | PASS | 主页、游戏库、播放集、Mod 库、工坊、创作、DLC、存档、成就、诊断、设置均有真实页面；截图见 `ACCEPTANCE.md`。 |
| UI-SEG | 全局单选分段控件 | `shared_page::{segmented_group, segment_item}` | PARTIAL | 暂存版本 212 项相关单测通过。150% 下成就筛选和工坊范围、已安装筛选显示正常，工坊点击切换通过，见 evidence/screenshots/segments-ach.png、segments-updates.png。其余页面、键盘及其他缩放未完整实测。 |
| UI-02 | 紧凑视觉、真实图片、窄窗、键盘与 DPI | `src/ui/**` | PARTIAL | 默认、窄窗、键盘和真实图片已验证；中英切换、IME 与高 DPI 未逐项完成；单一 36 DIP 窗口栏与 Windows 外壳行为未实机复测。 |
| UI-03 | 单一 36 DIP 自绘窗口栏、Windows 外壳行为与 DPI | `src/ui/shell/**` | NOT_RUN | 规范：单一 36 DIP 窗口栏，全路由使用统一不透明 `TOPBAR`；无独立顶栏、路由页名与全局游戏选择器，左侧固定品牌。折叠键位于侧栏首行且展开/折叠两态均可点击；首页原画仅在顶栏下、侧栏右的内容容器内按实际宽高填充、居中并裁剪。拖动/双击/右键系统菜单/四边缩放/边缘贴靠/Win11 Snap Layouts/DWM 圆角投影/置顶/关闭悬停红待完整实机验收（100%/150%/200%）。 |
| QA-01 | 回归测试、真实数据只读与写入验收 | `cargo test --locked`, 独立脚本 | PASS | `evidence/logs/test/integration-test-final.log` 全绿；真实探针 COMPLETE；可逆 HOI4 写入 PASS。 |
| QA-02 | 同机 WinUI 与 Rust Release 帧级性能对照 | `tools/perf-bench.ps1` | NOT_RUN | `evidence/perf/results.md`：`PERF_RESULT=UNKNOWN`，无 PresentMon，未采集帧或滚动 p95。 |
| QA-02A | Rust 子页面打开的可见响应和过渡 | Windows 输入与屏幕像素采样 | PARTIAL | 已测模组库存宽窄详情、主导航、Steam 工坊详情与标签、成就详情。库存文件探测和导航保存移到后台后，Debug 实测库存点选、宽窄详情、侧栏导航和重启恢复。Release 优化复测、真实 Present 帧时间及阶段归因待测。见 [子页面打开性能测量](../../evidence/qa/transition-performance.md)。 |
| QA-03 | Release 无参数实机启动、逐页导航与打包 smoke | Release 与 installer | PARTIAL | 窗口级导航、创建播放集、搜索、滚动、安装烟测通过；GUI subsystem 验证只弹应用窗口。真实游戏进程与游戏内验证未跑。 |

## 游戏 × 能力矩阵

本机真实只读证据：`evidence/qa/real-data-probe.md`，7 游戏、6 数据域、`PROBE_RESULT=COMPLETE`。

| 游戏 | 支持等级与格式 | Mods | 工坊 | DLC | 存档 | 成就 | 日志/崩溃 | 读写验收 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Cities: Skylines | LaunchOnly | 0 | 85 | 0 | 0 | 0 | 0 | PASS：核心层拒绝播放集写入，文件未变 |
| Cities: Skylines II | Full / playset_config_v1 | 9 | 0 | 0 | 8 | 0 | 58 | PASS：隔离副本播放集读写重开 |
| Crusader Kings III | Full / dlc_load_v0 | 386 | 370 | 26 | 4 | 218 | 16 | PASS：隔离副本播放集与 DLC 读写重开 |
| Europa Universalis V | Full / playsets.json v2，本机未安装 | 0 | 22 | 4 | 27 | 87 | 28 | PARTIAL：只读发现与数据探针，未做副本写 |
| Hearts of Iron IV | Full / dlc_load_v0 | 79 | 78 | 8 | 0 | 298 | 0 | PASS：隔离副本与真实可逆写入 |
| Stellaris | Full / dlc_load_v0 | 312 | 307 | 31 | 27 | 226 | 19 | PASS：隔离副本播放集与 DLC 读写重开 |
| Victoria 3 | Full / content_load_v1_1 | 73 | 72 | 18 | 20 | 152 | 61 | PASS：隔离副本播放集与 DLC 读写重开 |

EU4、Imperator、Millennia、AoW4、Prison Architect 在本机未安装，仅有通用适配器与基线代码路径，不标实机 PASS。未登记但带 `launcher-settings.json` 的游戏按 Unsupported 降级显示。

## 明确缺口清单

| 缺口 | 状态 | 当前入口与边界 |
| --- | --- | --- |
| Steamworks 订阅写入、取消订阅与下载状态回流 | NOT_RUN | 订阅**状态读回**已实机通过（CS1 `stateBits=5`）；订阅/取消订阅写入会改用户账号状态，本轮未执行。页面已直接调用 Steamworks 宿主，旧的 `workshop-actions.json` 本地队列已删除。 |
| 真实 Steam Mod 发布与更新 | NOT_RUN | 发布链路已接通 `--steam-host workshop_publish` 短命宿主，创作页二次确认后调用并回写工坊 ID；**实机写入未执行**，需要明确授权的测试条目。`mod_studio::publish_draft` 仍是显式拒绝的无人值守入口。 |
| 成就页面级 GUI 交互与降级路径实测 | NOT_RUN | 真实解锁时间与全球比例已由宿主实机读回（CS1 135/22、V3 152/27、CK3 218/55）；本机会话无可交互桌面，页面搜索/筛选/切游戏/滚动/窄窗与 Steam 未运行、未登录、无数据三条降级路径未实测。 |
| DLC 补丁应用与恢复 | PASS（fixture） / NOT_RUN（真实游戏内加载） | 后端应用、恢复与状态机；`tests/dlc_studio.rs` 与 `src/dlc/patch.rs`；页面确认流已接。 |
| Paradox 真实账号登录、续期和服务端退出 | NOT_RUN | 已接账号 UI 和 DPAPI，模拟登录、持久化、续期、失效和本地退出通过。服务器会话撤销未接入。 |
| 更新暂存退出后自动替换 | PARTIAL | 主线 Cargo 回归已通过。隔离回滚和重启 7 项验证通过。真实 Inno 的当前用户安装版以本地 SDK 开发包验证过，见 SDK-02。每机器 UAC 和正式发布渠道待验收。 |
| 每机器安装与正式发布渠道 | NOT_RUN | 需 UAC 与真实发布环境；本地 smoke 不覆盖。 |
| 真实游戏进程启动与游戏内加载验证 | NOT_RUN | 未启动任何真实游戏，只验证计划与可逆配置写读回。 |
| WinUI 与 Rust 帧级性能对照 | NOT_RUN | 无 PresentMon 和可比帧口径，诚实 UNKNOWN。 |
| 中文输入法、高 DPI 与英文逐页验收 | NOT_RUN | 截图和键盘验收覆盖默认与窄窗；这些场景未在最终轮逐项采集。 |

本文件按当前工作树和证据真实状态维护。后续若补齐任一缺口，需同时更新本矩阵与 `ACCEPTANCE.md`，不得只改 UI 文案。

## 更新与回退专项（2026-12-20，更新线）

- 改动范围：`src/updates/{mod,persistence,install.ps1}`、`src/ui/pages/updates/{entry,lifecycle,download,state,sections,status}.rs`、`src/ui/pages/updates.rs`、`src/ui/shell/actions/updates.rs`、`tests/updates.rs`；`src/ui/pages/mod.rs` 仍由壳层调用 `updates::render`，页面按需通过 `attach_store` 接共享 Store，不改跨线共享入口。
- 生效调用点：首页 `AppView::stage_update` → `updates::stage_update_recorded`；检查统一 `updates::check_and_record` 并回填页面状态；更新页 `begin_download` → `updates::prepare_staged`；`install` → `launch_installer`；`ensure_state`/`shell_check_finished` → `consume_install_result`。
- 隔离证据：`evidence/qa/updates/updater-rollback-cases.json`（实际 `src/updates/install.ps1` + mock 安装器 7 例 PASS）；`evidence/qa/updates/updates-line-evidence-20261220.json`（范围、测试名与待测项；`rustTestsNotRun=true`）。
- 2026-12-25，`cargo test -j 2 --locked` 已覆盖更新集成测试与持久化单测。正式候选包的每机器安装、真实账号下升级和正式更新渠道仍待验收，UPD-02 保持 PARTIAL。

## 页面基础样式与创意工坊详情回归

| 项目 | 状态 | 本轮证据 |
| --- | --- | --- |
| 创意工坊平台入口 | PASS | Windows 当前调试构建实测 CK3 目录顶部的 Steam 创意工坊和 Paradox Mods 同级标签。切换后两边分别保留搜索词、第 2 页和滚动位置，Paradox 标签筛选保留，两边详情均返回所属目录。Steam 宽窗没有「更多」，窄窗「选项」提供筛选、排序和视图，左侧「下载管理」可直接打开。都市 II 直接进入 Paradox Mods，没有平台选择。工坊相关单测 102 项通过。截图见 [平台入口验收](../../evidence/screenshots/workshop-source-tabs/)。 |
| Paradox Mods 详情 | PARTIAL | 都市 II 的 Map Generator（168768）实测长 Markdown 简介、9 张图的前后切换、放大和还原、窄窗布局、返回目录。修正详情分区标题复用无障碍节点 ID 导致的闪退。有依赖条目、图片请求失败重试及实际订阅、取消订阅和下载未复测。 |
| Paradox Mods 讨论与版本 | PARTIAL | 隔离 Windows 构建打开 Skyve（75804），实测真实讨论及第二页追加、展开 v1.4.0 日志、历史版本翻页和进入 v1.4.0 单独详情。版本 78 的 ZIP 从应用保存成功，大小 9,143,709 字节，读取归档内 Skyve.App.dll 版本为 1.4.0。Steam 用 CK3 原网格和真实条目复查了评论、更新日志及「更多」菜单。SDK 2.5 宿主构建及论坛引用格式测试通过。已关联账号的发帖与指定帖回复仍需在获准测试主题实测。 |
| Paradox Mods 目录与详情对齐、内容翻译 | PASS | 当前 Windows 调试构建在隔离数据根实测 CK3 从 Steam「更多」切入、目录译名与翻页、键盘打开另一条目及译文隔离、HTML 简介和加载后的论坛补译。都市 II 直接进入并搜索 Skyve，窄窗验证单列详情和历史版本 v1.4.0 的译文。以缺少 API 配置的隔离设置验证失败时保留原文并可单段重试。工坊相关单测 45 项通过。截图见 [本轮验收](../../evidence/screenshots/paradox-ui-translation/)。 |
| Steam 与 Paradox Mods 翻译目标语言 | PASS | 旧构建在隔离数据根中读到缓存目录的旧中文设置，英文界面选择跟随后仍得到中文。当前 Windows 调试构建以相同配置实测 CK3 Steam 的英文原文、中文条目英译，以及从「更多」进入 Paradox Mods 后将土耳其语条目译成英文。英文界面显式选中文后回到详情，旧英文译文已清除，再翻译得到中文。中文界面跟随设置译为中文。两平台均实测失败后保留原文、恢复服务后单段重试成功，并检查了 Paradox 历史版本日志的翻译入口。工坊相关单测 102 项通过。截图见 [翻译目标语言验收](../../evidence/screenshots/workshop-target-language/)。 |
| Paradox Mods 整页翻译反馈 | PASS | Windows 调试构建在三个隔离数据根打开 CK3 的 Strategyturk 土耳其语补丁（11367），从简介正文右键执行「翻译本页」。关闭翻译时只显示一条设置提示，连接失败时保留原文并显示一个「重试翻译」按钮，点击可重新发起。开启 Google 翻译后在同一页看到简介和更新日志的中文译文。工坊相关单测 86 项通过。 |
| 全站基础样式 | PARTIAL | 本轮开发构建和创意工坊相关 42 项测试通过，隔离数据根的 Windows 桌面进程导航 16 个路由并正常退出。共享空白、加载和错误组件已对齐，统一下载页去掉独立标题并采用共享状态。逐页宽窄窗、完整键盘路径和多 DPI 视觉验收待做。 |
| 下拉菜单标准尺寸 | PARTIAL | Windows 150% 系统 DPI 下，应用字号 100% 宽窗和 125% 窄窗实测下载管理筛选、Mod 库排序、设置分类及字体搜索。下载管理搜索与筛选触发区等高，窄窗换行。隔离演示数据的 16 路由导航通过，定向单测 126 项通过。真实游戏数据的动态详情菜单及其他系统 DPI 未逐项实点。见 [下载管理窄窗](../../evidence/screenshots/dropdown-standard-downloads-125.png)、[设置窄窗](../../evidence/screenshots/dropdown-standard-settings-125.png) 和 [路由日志](../../evidence/logs/dropdown-standard-page-smoke.log)。 |
