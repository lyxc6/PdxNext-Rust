# 验收记录

计时起点：2026-12-18 03:49（Asia/Hong_Hong）。只读基线：旧 WinUI 实例 @ `bf01e13f62cc70bd2c10e77f84d3f08729a8e96f`（1.4.10）。
所有命令从仓库根执行。状态口径：`PASS` 有本轮可复现证据；`PARTIAL` 仅部分路径通过；`NOT_RUN` 入口存在但未验证；`NOT_IMPLEMENTED` 明确缺口。

## 环境

- Rust：`rustc 1.100.1 (20ddd0171 2026-11-25)`，`cargo 1.100.1`，`stable-x86_64-pc-windows-msvc`；CMake 4.4.4；Windows build `10.0.26300.0`。
- GPUI Kit：`gpui-kit 0.11.0`（本机离线缓存可用；计划基线 1.0.0 不在本机缓存）。
- Steam 库：本机多个 Steam 库（路径从环境/注册表读取，验收记录不复述本机绝对路径）。
- 显示器 3840x2160，Rust 窗口 144 DPI（150%）；刷新率未测（WMI 在本会话被拒）。

## 构建与测试

| 命令 | 退出码 | 结果 |
| --- | ---: | --- |
| `cargo test --locked --offline --all-targets` | 0 | 见下方「最终冻结构建」小节的最终数字；历史记录见 `evidence/logs/test/integration-test-final.log` |
| `cargo check --locked --offline --all-targets` | 0 | 无错误，仅 30 条 warning，见 `evidence/logs/test/integration-check-2.log` |
| `cargo build --release --locked --offline --bins` | 0 | `target\release\pdxnext-rust.exe`（GUI subsystem=2）、`target\release\pdxnext-mcp.exe`（subsystem=3） |
| `cargo build --release --offline`（installer crate） | 0 | `dist\installer\PdxNext-Setup-0.1.0.exe`，32,669,184 B，SHA256 `90ff0ea4f34661707bb570b6096467cae3c1bc39d14f990c3ba4b710eca9d3a1` |

## 真实数据（只读）验收

`pwsh -File tools\real-data-probe.ps1 -Backend RustTest` → exit 0，`PROBE_RESULT=COMPLETE GAMES=7 BACKEND=rust-test`。
证据：`evidence/qa/real-data-probe.json`、`evidence/qa/real-data-probe.md`。

| 游戏 | Mods | 工坊 | DLC | 存档 | 成就 | 日志/崩溃 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Cities: Skylines | 0 | 85 | 0 | 0 | 0 | 0 |
| Cities: Skylines II | 9 | 0 | 0 | 8 | 0 | 58 |
| Crusader Kings III | 386 | 370 | 26 | 4 | 218 | 16 |
| Europa Universalis V | 0 | 22 | 4 | 27 | 87 | 28 |
| Hearts of Iron IV | 79 | 78 | 8 | 0 | 298 | 0 |
| Stellaris | 312 | 307 | 31 | 27 | 226 | 19 |
| Victoria 3 | 73 | 72 | 18 | 20 | 152 | 61 |

探针只读，不启动游戏、不写任何游戏目录。

## 真实数据副本写入与重开读回

`pwsh -File tools\real-copy-write-smoke.ps1` → exit 0，`REAL_COPY_WRITE_RESULT=PASS PASSED=6 FAILED=0`。
证据：`evidence/qa/real-copy-write.json`。

- 隔离副本上完成：创建播放集 → 加入/启停 Mod → 激活写加载文件 → 关闭后新 `PlaySetService` 读回 active/enabled。
- 覆盖格式：`dlc_load_v0`（CK3/Stellaris/HOI4）、`content_load_v1_1`（Victoria 3）、`playset_config_v1`（CS2）。
- DLC toggle 在副本上开关并在重开后读回（CK3/V3/Stellaris/HOI4）。
- 无关字段 sentinel 在所有写入路径保留；真实源加载文件 SHA-256 前后一致；临时副本已清理。
- Cities: Skylines（仅启动）激活返回 `Unsupported` 且未写入加载文件——核心层守卫由 `src/playsets/mod.rs` 与 `src/games/loadfile.rs` 实现，并有 `tests/games_playsets.rs::launch_only_game_refuses_playset_activation_without_touching_load_file` 覆盖。

## 实机真实用户目录写入（可逆）

`pwsh -File tools\real-machine-write-smoke.ps1` → exit 0，`result=PASS`。证据：`evidence/qa/real-machine-write.json`。

- 目标：HOI4 用户目录下的 `dlc_load.json`（唯一被写入的文件；本机绝对路径不入库）。
- 原始 SHA256 `d8016e30…9ae8e7`（19 B，`{"enabled_mods":[]}`）→ 写后 `571b85cf…9269d`（62 B，`enabled_mods=["mod/ugc_2666421020.mod"]`）→ 恢复后 `d8016e30…9ae8e7`（19 B）。
- 读回：新 `PlaySetService` 返回 active=true 且播放集内该 Mod enabled=true；重新 `mods::scan_mods` 读回 enabled=true。
- 恢复：Rust Drop guard + PowerShell finally 双重保护，`exactBytesEqualOriginal=true`、`externalChangeDetected=false`，并与 `evidence/live/dlc_load.original.json` 逐字节一致。
- 未启动游戏，未触碰其它游戏文件。

## MCP

`pwsh -File tools\mcp-smoke.ps1` → exit 0，`MCP_SMOKE_RESULT=PASS`。证据：`evidence/qa/mcp-smoke.json`。
只读 9 工具、授权 22 工具、错误密钥拒写且设置未变、白名单外键拒绝、审计 5 条（3 ok / 2 error）、明文访问密钥未落盘、禁用后 0 工具且调用被拒。

## Steamworks 真实成就读回

成就线用短命宿主进程读取真实 Steam 客户端数据：宿主只加载一份游戏 `steam_api64.dll`，读完全部条目、解锁时间与全球比例后立即退出，启动器主进程不调用 `SteamAPI_Init`。
实机结果（Steam 在线、账号 410453454 / SteamID 76561198370719182）：

| 游戏 | Steam App ID | 总数 | 已解锁 | 带解锁时间 | 带全球比例 |
| --- | ---: | ---: | ---: | --- | --- |
| Cities: Skylines | 255710 | 135 | 22 | 22 | 135 |
| Victoria 3 | 529340 | 152 | 27 | 27 | 152 |
| Crusader Kings III | 1158310 | 218 | 55 | 55 | 218 |

- Steam 客户端缓存路径（`querycache` + 二进制 KV 兜底）给出同样的 135/22、152/27、218/55，并带中文名与解锁时间。
- 账号识别：`ActiveUser` 支持 `0x` 十六进制（本机 `0x187705ce`）；值为 0 或未知时不回退到其它 `userdata` 目录，避免显示已退出账号的数据。
- Steam 未运行 / 未登录 / 无该游戏数据三条降级路径在代码与单元测试中区分，**本轮未实机触发**（测试时 Steam 在线已登录）。
- 真实数据断言放在 `#[ignore]` 独立 smoke（`tests/achievements_steam.rs`），普通 `cargo test` 使用 fixture，不随账号进度随机失败。
- 页面级 GUI 交互（搜索、筛选、切游戏、滚动、窄窗）**未实测**：本机会话无可交互桌面，只能截图。

## 工坊真实订阅状态读回

工坊订阅经同一个短命宿主执行 `--steam-host workshop_status|workshop_subscribe|workshop_unsubscribe <app_id> <dll> <item_id>`。

- Cities: Skylines（app 255710）实机读回 `stateBits=5`，即「已订阅 + 已安装」。
- Victoria 3（app 529340）原实现取 `SteamUser` 接口失败，已改为与成就线一致的 `SteamInternal_FindOrCreateUserInterface` 优先路径；**该修复尚未复测**。
- 真实订阅/取消订阅写入**未执行**：会改动用户账号的 Steam 订阅状态，本轮只做只读状态读回。
- 工坊在线浏览、搜索、详情、依赖、评论、更新日志、封面缓存与简介翻译由 `tests/workshop_live.rs` 独立 smoke 覆盖（两款游戏在线 + 断网缓存回落），退出码 0。

## Mod 创作发布链路

创作页的真实发布走同一个短命宿主：主进程把发布请求写成 JSON，交给 `--steam-host workshop_publish <app_id> <dll> <request.json>` 子进程，子进程只加载一次 `steam_api64.dll` 并执行 CreateItem → StartItemUpdate → 标题/简介/内容/封面/标签/可见性/附加预览 → SubmitItemUpdate → 多语言二次提交，最后写一行 `PDXNEXT-STEAM-HOST ` 结果并退出。

- 载荷构建、越界拒绝、宿主失败回报（缺请求文件、缺 DLL）由 `tests/workshop_publish.rs` 覆盖，不触碰账号。
- 创作页按钮在上传前有二次确认，成功后把 Steam 返回的工坊 ID 写回本地草稿。
- **实机发布未执行**：真实发布会改动账号工坊内容，需要明确授权的测试条目，本轮只做只读与失败路径验证。

## 安装与更新

| 命令 | 退出码 | 结果 |
| --- | ---: | --- |
| `pwsh -File tools\build-installer.ps1 -SkipAppBuild` | 0 | 生成 Setup + `dist/installer/update.json`（含 SHA256 与 size） |
| `pwsh -File tools\test-installer.ps1 -Mode All` | 0 | `INSTALLER_TEST_RESULT=PASS cases=2`：默认每用户安装、自定义非 ASCII 目录覆盖安装；均校验 exe 哈希、开始菜单快捷方式、受控 HKCU 卸载项、隔离启动（窗口类 `Zed::Window`、标题 PdxNext、约 0.5 s 打开、退出码 0）、覆盖安装保留 data、卸载移除程序文件/注册表/快捷方式并保留 data 与哨兵文件 |
| `pwsh -File tools\test-updater.ps1` | 0 | 本地清单解析 → 复制 → SHA-256 校验通过；错哈希被拒 |

证据：`evidence/qa/installer-smoke.json`、`evidence/logs/installer/updater-smoke.json`。

## 运行时 UI 验收

窗口级截图（WinApp `ui screenshot -w <hwnd>`，无桌面浮层）见 `evidence/screenshots/`。

- 首页：`evidence/screenshots/product/final-home-victoria3.png`、`evidence/screenshots/product/final-home-v3.png`、`evidence/screenshots/product/product-home.png`，窄窗对照见 `evidence/screenshots/history/home-polish/home-polish-*.png`。
- 游戏库：`evidence/screenshots/history/v3/v3-library-final.png`（真实封面/小图、详情、版本/Steam App ID/格式版本/能力）、`evidence/screenshots/history/v3/v3-library-keyboard-down.png`（键盘 Down 改变选中与详情）、`evidence/screenshots/history/v3/v3-library-narrow-final.png`（1614x1122 窄窗）。
- Mod 库：`evidence/screenshots/history/v3/v3-modlibrary-cs2.png`（9 Mod，搜索/筛选/详情）、`evidence/screenshots/history/v3/v3-modlibrary-search.png`（搜索过滤为 1 条）、`evidence/screenshots/history/v3/v3-modlibrary-ck3.png` 与 `evidence/screenshots/history/v3/v3-modlibrary-ck3-scroll-final.png`（386 项真实 Mod 滚动到第 13–22 行）。
- 播放集：`evidence/screenshots/history/v3/v3-playsets.png`（空态）、`evidence/screenshots/history/v3/v3-playsets-created.png`（创建播放集后可添加 Mod、激活并写入游戏）。
- 设置/诊断：`evidence/screenshots/history/v3/v3-settings.png`（常规/账号/AI·MCP/语言/安装与更新子标签）、`evidence/screenshots/history/v3/v3-diagnostics.png`（性能/日志/崩溃分析、缓存占用、脱敏设置导出）。
- 三页改前改后同尺寸对照：`evidence/screenshots/ui-polish/baseline-*.png` 与 `after-*.png`（含 915x657 窄窗）。
- 窗口级截图曾被系统开始菜单遮挡的 `evidence/screenshots/history/v3/v3-home.png` 已作废，不作为验收证据。

### 窗口栏与游戏切换（本轮仅更新规范，状态 NOT_RUN）

以下为本轮文档定稿、尚待实机复测的验收项，按 `docs/design/UI-SPEC.md` 第 2.1、2.2、2.3 与第 8 节执行：

- 单一 36 DIP 自绘窗口栏，无独立顶栏、路由页名与全局游戏选择器；左上固定品牌，右侧置顶/最小化/最大化/关闭。所有路由的窗口栏均为统一不透明 `TOPBAR`，首页原画不进入窗口栏。
- Windows 行为：拖动、双击最大化/还原、右键系统菜单、四边缩放、边缘贴靠、Win11 Snap Layouts、DWM 圆角与投影、置顶持久化、关闭悬停红底。
- DPI 实机：100%、150%、200% 下窗口栏 36 DIP、窗口控件图标 10–12 DIP、侧栏 56/192 保持不变。
- 游戏库切换：单击预览不切换、双击设为当前并回首页、右键启动/设为当前/打开目录、键盘可达、重开恢复当前游戏。
- 折叠键位于侧栏首行，展开与折叠两态都可见、可点击并与导航图标同轴；首页原画、自定义背景、切换动画与遮罩只在顶栏下方、侧栏右侧的内容容器内绘制并裁剪，内容按该容器中轴居中。
- 状态：NOT_RUN（Windows 外壳行为与多 DPI 尚待完整实机验收）。

## Windows GUI 子系统

用户报告点击 Release exe 会弹出整扇黑色 Windows Terminal。根因：主 bin 未设置 GUI subsystem，PE Optional Header Subsystem=3。
修复：`src/main.rs` 顶部 `#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]`；`--help`/参数错误改为复用已存在的父控制台（`AttachConsole(ATTACH_PARENT_PROCESS)`，不分配新控制台）；`pdxnext-mcp` 保持独立 CUI stdio 入口不变。

- PE 校验：主 exe Subsystem=2，MCP exe Subsystem=3。证据：`evidence/qa/gui-subsystem.json`。
- 启动验证：资源管理器启动与快捷方式启动各只出现 `Zed::Window`「PdxNext」窗口，无新增 conhost/Windows Terminal 进程。
- CLI：`--help` 输出可见且退出码 0；无效参数退出码 2 并打印错误。

## 性能

`tools/perf-bench.ps1` 就绪但**未采集帧级指标**：本机无 PresentMon，WinUI ETW 与 GPUI present 不可直接比较，刷新率亦不可读。
`evidence/perf/results.md` 记为 `PERF_RESULT=UNKNOWN`，冷启动/切页/滚动 p95/搜索延迟四项均为 `NOT_RUN`。不做伪精确结论。

## 未完成 / 明确缺口

- 真实 Steamworks 订阅/取消订阅写入与下载状态回流、真实 Mod 发布（状态读回已实机验证，写入未执行；发布按钮明确禁用）。
- 成就页面级 GUI 交互（搜索/筛选/切游戏/滚动/窄窗）未实测：本机会话无可交互桌面，只完成真实数据读回与截图。
- DLC 本地补丁的真实游戏内加载与卸载（fixture 和隔离副本的应用/恢复已验证；不触碰用户真实安装）。
- Paradox 真实账号已用于读取都市 II 云端播放集并下载一个已订阅 Mod。真实新订阅、讨论写入和逐款游戏内加载待验收。见 [能力矩阵](FEATURE-MATRIX.md)。
- 退出后自动替换已通过主线 Cargo 回归和 7 项隔离回滚验证。当前用户安装版和便携版已用本地 SDK 开发包验证。正式候选包的更新验收见 [功能矩阵](FEATURE-MATRIX.md)。
- 每机器安装、授权 SDK 输入和正式更新渠道待验收。当前 GitHub 仓库为私有仓库，2026-12-25 匿名请求默认更新清单返回 HTTP 404。发布前需要确定客户端可访问的更新地址。
- 真实游戏进程交接与游戏内加载验证（本轮未启动任何游戏）。
- 同机 WinUI/Rust 帧级性能对照（口径不可采集）。
- 首页正式公告（无真实数据源，整块隐藏）。

## v0.1.3 本地候选验收

Release 主程序、MCP、Inno 安装器和便携 ZIP 已在 Windows x64 用本地 SDK 开发输入构建。16 路由巡检、都市 II 匿名目录、隔离当前用户安装和 0.1.2 → 0.1.3 便携升级均通过。两种交付方式分别核对 199 项应用文件。正式发布所需的授权 SDK 输入和更新分发地址待确认。见 [候选记录](../../evidence/qa/release-0.1.3.md)。

## DLC 本地补丁（隔离与 fixture）

- 入口：DLC 页底部「本地补丁状态」；状态覆盖不可用、未检测到 API、已识别原版、版本未验证、已应用、其他工具补丁、可能被 Steam 更新覆盖。
- 写入安全：应用前必须二次确认；未知原版额外确认；先核对目标游戏自己的备份与第三方 `cream_api.ini`，拒绝覆盖；使用同目录临时文件原子替换；成功后读回状态。
- 恢复安全：只把本应用 loader 换回目标游戏自己的 `_o` 备份，只删除带 `; PdxNext` 标记的 ini；第三方文件保留。
- 隔离证据：`src/dlc/patch.rs` 3/3（确认闸门、原字节恢复、第三方保护）；`tests/dlc_studio.rs` 2/2（Victoria 3 app 529340、幂等重应用、空安装与第三方拒绝）。
- 边界：补丁只改变本地授权读取，不下载或提供 DLC 内容；真实游戏内加载/卸载未执行。本机 Stellaris 已存在旧整合包 loader 与 `_o` 备份，本应用只读识别，不接管。
## 视觉基线

按更新后的 `../planning/IMPLEMENTATION-PLAN.md`「产品视觉与截图验收」：全局 Linear 现代暗色，工具页参考 Longbridge Pro 与 Zed 的密集操作布局，媒体页沿用 Spotify 的内容层次与旧版 PdxNext 的游戏美术。

- `src/ui/theme.rs` 统一语义 token（背景、正文、次要文字、分隔线、强调、选中、焦点、危险），旧金色装饰色已停用；页面内不再写死颜色。
- `src/ui/shared/mod.rs` 统一按钮、输入、筛选、提示、空态、加载、错误、确认与 toast 组件；控件高度收敛到 32 DIP，页标题 20–22 DIP。
- `src/ui/shell/mod.rs` 用单一 36 DIP 自绘窗口栏，取代旧「系统标题栏 + 内部 44 DIP 顶栏」。窗口栏右侧依次为置顶、最小化、最大化/还原、关闭，每个按钮宽 46 DIP、图标 10–12 DIP，关闭悬停红底。壳层不再有独立应用顶栏，也不放全局游戏选择器。
- 侧栏首页默认折叠 56、管理页默认展开 200，用户折叠偏好持久化。管理页品牌在侧栏顶部，页标题只在窗口栏顶行、与窗口控件同排。游戏切换只在游戏库，单击预览不切换、双击设为当前并回首页、右键给启动/设为当前/打开目录。
- 游戏配色只保留在首页美术区域（真实主题背景与字标），不进入壳层。

## 产物与提交

- Release 可执行文件：`仓库根\target\release\pdxnext-rust.exe`
- MCP 可执行文件：`仓库根\target\release\pdxnext-mcp.exe`
- 安装包：`仓库根\dist\installer\PdxNext-Setup-0.1.0.exe`
- 更新清单：`仓库根\dist\installer\update.json`
- Git 提交号：见 `git rev-parse HEAD`（最终提交后填入）。

启动命令：

```powershell
.\target\release\pdxnext-rust.exe                 # 完整产品，扫描真实游戏
.\target\release\pdxnext-rust.exe --data-root .\local-data
```

## 更新与回退（更新线专项）

- 实现调用点：`updates::prepare_staged`（`src/updates/persistence.rs`；校验通过且清单哈希未变化才登记就绪，失败/取消/清单变化清理 `updates/package-*`）；`updates::stage_update_recorded`（首页暂存走共享 Store，不再写无消费者的 `pending-update.json`）；`AppView::check_updates`（`src/ui/shell/actions/updates.rs`）统一 `check_and_record` 并同步页面；页面 `entry.rs` 的 `attach_store`/`shell_check_finished` 只消费一次安装结果。
- 安装助手（`src/updates/install.ps1`）：备份原 exe 并校验哈希；安装器失败时原子恢复原 exe 并校验，回滚成功才重启旧版；备份不可信时保留备份、报告回滚失败且不启动坏目标；成功替换后重启新版，重启失败报告且不回滚；结果显示区分“已安装 / 失败已回滚 / 失败回滚未完成”（`status.rs::install_result_title/format_install_result`）。
- 隔离证据：`evidence/qa/updates/updater-rollback-cases.json`（实际脚本 + mock，7/7）；可重跑命令 `pwsh -NoProfile -File local-artifacts/updater-harness/cases.ps1`（只在 `local-artifacts` 与 `evidence/qa/updates` 写入，不触碰真实数据/桌面）。
- 待主线验证（本线未运行 Cargo）：`cargo test --locked -j 2 --test updates`（4 用例，含清单变化丢弃未注册包）；`cargo test --locked -j 2 --lib updates`（`staged_package_is_only_ready_after_verification_and_is_cleaned_on_reject`、`install_result_titles_keep_success_rollback_and_plain_failure_distinct`、`install_result_detail_explains_unrecovered_rollback_without_dropping_cause`）、`--lib updates::tests`；真实 Inno 升级/UAC/正式渠道 NOT_RUN。
