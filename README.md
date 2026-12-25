# PdxNext-Rust

Windows x64 上的 Paradox 游戏启动器、播放集与 Mod 管理工具，使用 Rust 与 GPUI Kit 重写。应用无参数启动会扫描本机 Steam 库与已发现的游戏安装，并进入完整产品界面；旧 HOI4 管理入口保留为 `--demo` / `--user-dir` 回归模式。

## 当前版本与边界

当前开发版本 `0.1.4`。逐项实现与验收证据见 [功能矩阵](docs/acceptance/FEATURE-MATRIX.md) 和 [验收说明](docs/acceptance/ACCEPTANCE.md)。本版改动见 [v0.1.4 发布说明](docs/releases/v0.1.4.md)。

- 真实 Steam 多库与独立库发现、游戏详情与启动计划、加载文件格式 0/1/1.1/EU5/CS2。
- 播放集创建/重命名/复制/删除/导入导出/激活、Mod 添加/启停/批量操作/排序、加载文件原子写与重开读回。
- 多来源 Mod 扫描、描述符解析与路径修复、自动排序依赖分析。
- Steam 工坊在线浏览、搜索、详情、依赖、评论和更新日志。官方 Steamworks 运行时提供订阅状态和操作入口。支持离线缓存、DLC 扫描及已拥有项开关。
- Paradox Mods 目录、账号会话、云端播放集核对、下载管理和都市 II 的 Skyve 缺失项导出。
- DLC 本地授权补丁：按状态检查 `steam_api64.dll` / `steam_api.dll`，显式确认后备份当前游戏自己的原版并应用 CreamAPI 式本地加载器与配置；可恢复原字节，只删除本应用生成的 `cream_api.ini`。
- Mod 草稿创建/读取/保存、发布字段预览、工坊条目绑定与 ZIP 打包。
- 存档摘要、备份/恢复副本/回收区/旧备份清理；本地化成就定义、过滤与详情，以及经 Steamworks 宿主读回的真实解锁状态、解锁时间与全球比例；日志摘要、崩溃候选 Mod 关联。
- 诊断脱敏报告、设置与账号边界、MCP stdio 服务与访问密钥授权、安装器与本地更新清单校验。

仍需实机验收的场景如下。每项的覆盖状态见功能矩阵。

- 真实 Steam 订阅、取消订阅、下载状态回流和 Mod 发布写入。
- DLC 本地补丁只影响本机授权读取，不下载或提供 DLC 内容；真实游戏内加载仍需实机验证，Stellaris 等手工整合包状态不会被静默接管。
- Paradox 真实新订阅、账号授权后的讨论发帖和回复，以及其他游戏的安装格式。
- 正式候选包的退出更新、整包替换和失败恢复。
- 正式发布渠道、每机器安装与真实游戏内加载验证；需要对应环境或授权，按实际结果记录。

## 视觉基线

全局采用 Linear 现代暗色，工具页参考 Longbridge Pro 与 Zed 的密集操作布局，媒体页沿用 Spotify 的内容层次与旧版 PdxNext 的游戏美术。
`src/ui/theme.rs` 提供统一语义 token（背景、正文、次要文字、分隔线、强调、选中、焦点、危险），`src/ui/shared/mod.rs` 提供统一控件，
游戏配色只保留在首页美术区域，不进入应用壳。

## 构建

环境要求：Windows x64、Rust stable `stable-x86_64-pc-windows-msvc`、MSVC C++ 构建工具与 Windows SDK。仓库依赖从本机 Cargo 缓存离线构建。

```powershell
$env:RUSTUP_TOOLCHAIN = '1.100.1'
cargo fmt --all -- --check
cargo test --locked --offline
cargo build --release --locked --offline
```

产物：

- `target\release\pdxnext-rust.exe`：GPUI 产品可执行文件。
- `target\release\pdxnext-mcp.exe`：stdio JSON-RPC MCP 可执行文件。
- `dist\installer\PdxNext-Setup-0.1.4.exe` 和 `PdxNext-Portable-0.1.4.zip`：随包提供 Steam 和 Paradox 运行时的正式包。

安装包与便携包通过 `cargo xtask package` 构建。构建机需要 Inno Setup、.NET 10 SDK 和经授权的固定版本 SDK 输入。见 [SDK 打包与发布](docs/planning/SDK-RUNTIME-RELEASE.md)。

```powershell
cargo xtask package
```

## 启动

```powershell
# 完整产品：发现真实游戏并进入主界面
.\target\release\pdxnext-rust.exe

# 使用独立数据根，避免影响正式应用数据和真实游戏配置
.\target\release\pdxnext-rust.exe --data-root .\local-data

# 旧 HOI4 回归 demo（独立临时目录）
.\target\release\pdxnext-rust.exe --demo

# 旧 HOI4 用户目录模式
.\target\release\pdxnext-rust.exe --user-dir "$([Environment]::GetFolderPath('MyDocuments'))\Paradox Interactive\Hearts of Iron IV"
```

应用数据根优先级为：`PDXNEXT_DATA_ROOT` / `--data-root`，其次安装器写入的安装目录模式 marker，最后 `%LOCALAPPDATA%\PdxNext-Rust\data`。正式模式的播放集、设置、缓存、审计与导出的报告都写入该数据根，不写官方启动器数据目录。

## 验证入口

- 全量回归：`cargo test --locked --offline --all-targets`
- 真实只读数据探针：`pwsh -NoProfile -ExecutionPolicy Bypass -File tools\real-data-probe.ps1 -Backend RustTest`
- MCP 授权/拒绝/审计烟测：`pwsh -NoProfile -ExecutionPolicy Bypass -File tools\mcp-smoke.ps1`
- 隔离安装/覆盖/卸载保留数据：`pwsh -NoProfile -ExecutionPolicy Bypass -File tools\test-installer.ps1 -Mode All`
- 本地更新清单与哈希：`pwsh -NoProfile -ExecutionPolicy Bypass -File tools\test-updater.ps1`
- 性能口径：`tools\perf-bench.ps1`（当前仅报告 `PERF_RESULT=UNKNOWN`，不把响应延迟冒充当帧率）

## 界面速览

- 当前游戏首页按游戏能力呈现真实背景、字标、主操作组与公告占位；没有可用主题资产时回落至真实封面。
- 单一 36 DIP 自绘窗口栏，无独立应用顶栏与全局游戏选择器。管理页品牌在侧栏顶部、页标题与窗口控件同排；首页侧栏默认折叠 56、窗口栏透明悬浮在原画上。
- 游戏库采用封面网格 + 选中详情，单击预览不切换、双击设为当前并回首页、右键启动/设为当前/打开目录。播放集与 Mod 库采用紧凑工具列表，统一筛选/搜索、选中状态、键盘选择与右侧详情。
- 设置收拢账号、AI/MCP、语言与安装更新；诊断收拢性能/日志与崩溃分析；正式导航不再展示占位徽章。
- 验收截图保存在 `evidence/screenshots/`，同尺寸改前/改后与真实运行结果在 `docs/acceptance/ACCEPTANCE.md` 中逐项引用。

## 数据与安全

- 写加载文件前保留未知字段与无关条目，写入采用临时文件替换并保留原文件冲突保护。
- 备份、缓存、播放集与 MCP 审计均位于独立数据根；代理凭据、翻译密钥与 MCP 明文访问密钥不进入日志或诊断导出。
- 真实游戏发现与数据探针默认只读；需要写入真实游戏目录的验收应先备份并恢复。

## 许可证

MIT。项目为非官方工具，与 Paradox Interactive 及各游戏发行商无关。
