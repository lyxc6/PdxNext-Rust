# 统一存储研究与新旧映射

> 负责人：数据库线。只读参考仓库 `G:/Work/paradox启动器`（基线 `main`，CHANGELOG 顶部 1.4.10）。
> 本文只记录源码证据、旧版存储事实和新版映射；实现见 `src/store/`。
> 本机执行模型核对：非 GPT 模型（SubQ Savant 1.4 Free，provider `opencode-go`），未使用 GPT 回退。

## 0. 结论摘要

- 旧版 PdxNext 已经有一条成熟的主线：**一个自有 SQLite 库 `data\pdxnext.sqlite` 是应用数据的事实源**，
  官方启动器的 `launcher-v2.sqlite` 只读，二者由投射器双向同步。旧版库使用 DELETE 日志、
  进程内写闸 + `BEGIN IMMEDIATE`、schema v6、迁移前备份、损坏库改名重建。
- 新版按本轮决策把**全部应用自有结构化持久数据**收进独立的 `<data_root>/pdxnext.sqlite`：
  偏好、窗口状态、播放集、持久缓存索引、草稿、调用记录、更新状态、会话标记。JSON/JSONL
  只做一次性导入与备份，成功后停止双写。设置不再保留 `settings.json`。
- 原始图片/缩略图继续是磁盘文件；SQLite 只存来源、相对路径、内容哈希、尺寸、字节数、
  验证信息与访问时间。
- 敏感值（翻译 API key、代理凭据、MCP 密钥明文之外的会话令牌等）只以 DPAPI 密文入库。
- 新版库与旧版库**互不读取**：新版使用自己的数据根和自己的 schema；旧库只在研究阶段只读。
- 跨进程一致性：WAL + `busy_timeout` + `BEGIN IMMEDIATE` 短事务；GUI 与 `pdxnext-mcp`
  共享同一数据根时由 SQLite 文件锁串行化，进程内再加一层写队列。

## 1. 旧版自有库（pdxnext.sqlite）

### 1.1 位置与生命周期

- 文件名常量 `PdxDatabase.FileName = "pdxnext.sqlite"`，位于旧数据根下
  （`src/PdxLauncher.Core/Storage/PdxDatabase.cs`）。
- 当前 schema 版本 `SchemaVersion = 6`（`PdxDatabase.cs:27`），版本号存在 `meta.schema_version`。
- 每次操作现开现关连接；写操作走 `Write<T>`（`PdxDatabase.cs:213`）：
  进程内按库路径的 `SemaphoreSlim` 串行 → `BEGIN IMMEDIATE` → 失败整事务 `ROLLBACK`。
- 打开时应用 pragma（`PdxDatabase.cs:316`）：`journal_mode=DELETE`、`foreign_keys=OFF`、
  `busy_timeout=5000`。官方库只读打开时使用 `SQLITE_OPEN_READONLY`
  （`src/PdxLauncher.Core/Playsets/SqliteConnection.cs`）。
- 建表/迁移幂等，只在 `schema_version` 真的要升级时复制 `pdxnext.sqlite.bak`；
  备份失败不阻断迁移（`PdxDatabase.cs:443` 起）。
- 库损坏：改名成 `pdxnext.sqlite.corrupt-<毫秒>` 后重建空库并记 Warn
  （`PdxDatabase.cs:561` `RecoverCorrupt`）。
- 一次性数据搬迁用 `meta` 闸门（`workshop-import-v2`），任一段解析失败就保留旧行下次重试，
  绝不为搬缓存删除用户数据（`PdxDatabase.cs:357` `EnsureWorkshopImport`）。

### 1.2 表与索引（v1–v6）

| 表 | 用途 | 关键列 / 主键 |
| --- | --- | --- |
| `meta` | schema 版本、导入闸门、投影标记 | `key` PK, `value` |
| `settings` | 单行设置 JSON | `id=1` CHECK, `json`, `updatedAt` |
| `session` | 单行登录会话 JSON | `id=1` CHECK, `json`, `updatedAt` |
| `documents` | 其余整份 JSON 文档 | `key` PK, `json`, `updatedAt` |
| `mods` | 多游戏 Mod 库 | `(gameId, id)` PK，路径/来源/版本/状态/缩略图等 |
| `playsets` | 播放集 | `(gameId, id)` PK，`isActive`, `loadOrder` |
| `playsets_mods` | 播放集 → Mod | `(gameId, playsetId, modId)`，`enabled`, `position` |
| `playsets_dlcs` | 播放集 → DLC | `(gameId, playsetId, dlcId)`，`enabled` |
| `workshop_items` | 创意工坊条目缓存 | `(source, id)` PK，元数据 + 详情 + 封面记账 |
| `workshop_covers` | 合集子项封面 | `(source, id)` PK，不占条目配额 |
| `workshop_pages` | 工坊详情页缓存 | `published_file_id` PK，`payload` JSON |
| `mcp_calls` | MCP 调用历史（最多 500） | 自增 id，`started_utc`，`tool_name`，`outcome`，`key_id` |
| `mcp_access_keys` | MCP 访问密钥摘要 | `id` PK，`key_hash`（SHA-256），`key_prefix`，能力 |
| `mcp_change_plans` | 旧的「提议→批准」表，1.4.10 起停用但保留 | `id` PK |

索引：`ix_mods_game`、`ix_playsets_mods`、`ix_playsets_dlcs`、`ix_workshop_items_game`、
`ix_workshop_items_fetched`、`ix_mcp_calls_started`、`ix_mcp_access_keys_prefix`、
`ix_mcp_calls_key`、`ix_mcp_change_plans_created`。

本机旧库实测（只读，`local-artifacts/inspect_old_db.py`）：schema_version=6、
journal_mode=delete、page_size=4096；`mcp_calls` 8 行、`mcp_change_plans` 6 行，
其余业务表 0 行（播放集/Mod 实际数据仍在官方 `launcher-v2.sqlite`，自有库只是镜像/兜底）。

### 1.3 各域行为

- **设置**：`AppSettingsStore`（`src/PdxLauncher.Core/Configuration/AppSettingsStore.cs:21`）
  正式落点是库里的 `settings` 文档；`Save` 立即写，`SaveDeferred` 300 ms 合并写，
  `Flush` 在关窗前兜底。读失败/损坏一律回默认值，不抛。
- **会话/凭据**：`PdxSessionStore`（`.../Accounts/PdxSessionStore.cs:23`）把
  `session` 存成库里的单行文档；`sessionToken`/`refreshToken` 先经 `ISecretProtector`
  （Windows 为 DPAPI）保护，邮箱/显示名明文只用于界面。
- **播放集/Mod**：`OwnDatabasePlaySetRepository`（`.../Playsets/OwnDatabasePlaySetRepository.cs:16`）
  以 `gameId` 隔离所有行；保存播放集时先在**同一事务**里 upsert `mods`，再整体替换
  `playsets_mods`（`:545` `SavePlaySetModsAsync`），激活播放集先清零再置一（`:682`）。
- **官方库投射**：`LauncherDbProjector`（`.../Playsets/LauncherDbProjector.cs:21`）在
  官方库存在时以官方库为准并镜像进自有库，官方库缺席时把自有库改动投射回去。
  用 `imported:<gameId>` / `pending-projection:<gameId>` / `projected:<gameId>` 三个
  meta 标记记录进度（`:77` `PrepareForReadAsync`、`:127` `SyncAfterOwnWriteAsync`、
  `:237` `ProjectAsync`）。**绝不主动创建官方库。**
- **工坊缓存**：`SqliteWorkshopItemStore`（`.../Online/SqliteWorkshopItemStore.cs:16`）
  一行一个「来源 + id」，批量 upsert 后只裁剪一次（`:113`、`:522`），封面单独记账
  （`:150`），合集标记只升不降，详情字段不被列表刷新覆盖。`SqliteWorkshopPageStore`
  一页一行，`fetched_utc` 单独成列用于 TTL 与淘汰。
- **MCP**：`McpAccessKeyStore`（`.../Mcp/McpAccessKeyStore.cs:12`）只存 SHA-256 哈希与
  前缀，校验用固定时间比较（`:72`）；`McpCallHistoryStore`（`.../Mcp/McpCallHistoryStore.cs:12`）
  只记工具名、结果、耗时、权限模式，容量 500（`:15`），插入后按时间裁剪（`:23`）。
  MCP 子进程与 GUI 共用同一个库（`src/PdxLauncher.Mcp/Program.cs:43`、
  `src/PdxLauncher.Mcp/McpTools.cs:74`）。
- **文档存储**：`SqliteJsonDocumentStore`（`.../Storage/SqliteJsonDocumentStore.cs:14`）
  把 `settings`/`session` 映射到单行表，其余键进 `documents`；`MeasureBytes` 与 `List`
  按前缀统计，LIKE 通配符显式转义。

## 2. 官方启动器库（只读）

- 路径 `<gameDataDir>\launcher-v2.sqlite`，用 `winsqlite3.dll` P/Invoke 访问，
  只读打开（`SqliteConnection.OpenReadOnly`），绝不因读取阻塞官方启动器写入。
- 表：`mods`、`playsets`、`playsets_mods`、`playsets_dlcs`、`key_value_pairs`、
  `mods_dependencies`、`dlc`、`metadata_relationships`、`ugc`、`transient_ownership`、
  `knex_migrations`（`G:/Work/paradox启动器/docs/DATA-FORMATS.md` 第 4 节）。
- 新版只读它来发现游戏与现有播放集，写回仍走游戏自己的加载文件；绝不改官方库。

## 3. 当前 Rust 仓库的持久化清单（迁移输入）

全部相对 `<data_root>`，源码行号为当前工作树：

| 数据 | 文件 | 证据 |
| --- | --- | --- |
| 设置/偏好/窗口状态 | `settings.json` | `src/settings/mod.rs:299` |
| 播放集 + 播放集内 Mod | `playsets.json` | `src/playsets/mod.rs:70` |
| MCP 调用记录 | `mcp-calls.jsonl` | `src/mcp/mod.rs:242`, `:279` |
| MCP 访问密钥 | `mcp-keys.json` | `src/mcp/keys.rs:136`, `:163` |
| 本地会话标记 | `account-session.json` | `src/accounts/mod.rs:76` |
| 首页新闻卡片索引 | `news-cards.json` | `src/ui/home_news.rs:23` |
| 新闻卡片图片 | `images/` | `src/ui/home_news.rs:24` |
| 工坊条目列表缓存 | `workshop-cache.json` | `src/workshop/cache.rs:15` |
| 工坊详情页缓存 | `<cache>/workshop-online/<sha256>.json` | `src/workshop/online.rs:984` |
| 工坊图片 | `<cache>/workshop-images/` | `src/workshop/images.rs:15` |
| 工坊订阅镜像 | `workshop-subscriptions.json` | `src/mcp/mod.rs:708` |
| Mod 发布草稿 | `upload-draft.json` | `src/mcp/mod.rs:689` |
| 成就缓存 | `achievement-cache/<game>.json`、`<app_id>.json` | `src/achievements/mod.rs:1494`, `:1503` |
| DLC 元数据缓存 | `<cache>/dlc/<app>-<lang>.json` | `src/dlc/catalog.rs:166` |
| 启动标记 | `startup.json` | `src/diagnostics/mod.rs:480` |
| 更新待装/结果 | `updates/pending-update.json`、`updates/last-install.txt`、`updates/package-*` | `src/updates/mod.rs:542` |
| 成就页偏好 | `page-preferences.json` | `src/ui/pages/achievements.rs:155` |

## 4. 新版存储设计（src/store）

### 4.1 文件与连接

- 唯一库：`<data_root>/pdxnext.sqlite`（`PDXNEXT_DATA_ROOT` / `--data-root` /
  `%LOCALAPPDATA%\PdxNext-Rust\data`，由 `paths::data_root()` 决定）。
- `PRAGMA journal_mode=WAL`、`synchronous=NORMAL`、`busy_timeout=5000`、
  `foreign_keys=ON`、`temp_store=MEMORY`。WAL 允许 GUI 读与 MCP 写并行；
  写事务一律 `BEGIN IMMEDIATE`，避免读→写升级死锁。
- 连接模型：写线程独占一个连接并按队列串行执行；读连接用小池复用。
  所有事务都是短事务：下载/校验/磁盘写入不得持有写事务。
- 跨进程：SQLite 文件锁 + busy timeout；忙超时返回可重试错误（`StoreError::Busy`）。
  同一数据根默认单实例约束由应用入口保证，库层仍按多进程安全设计。

### 4.2 Schema（v1）

- `meta(key PK, value)`
- `app_state(key PK, json, updated_at)`：偏好、窗口状态、草稿、订阅镜像、页偏好等整份文档。
- `settings(key PK, json, updated_at)` / `session(key PK, json, updated_at)`：单行文档，
  与旧版语义一致；凭据字段只存 DPAPI 密文。
- `mods(game_id, mod_id, ...)`、`playsets(...)`、`playset_mods(...)`、`playset_dlcs(...)`：
  对应旧版四张表，主键与索引保持同义。
- `workshop_items`、`workshop_covers`、`workshop_pages`：对应旧版三张表。
- `mcp_access_keys`、`mcp_calls`：对应旧版；不迁 `mcp_change_plans`（已停用，只备份）。
- `updates` 域：检查结果、活动传输、就绪包、安装移交、可一次性消费的安装结果。
- `image_cache`：URL 键 → 来源、相对路径、内容哈希、宽高、字节数、验证时间、访问时间。
- `scan_state(path PK, kind, size, mtime, hash, scanned_at)`：增量扫描用。
- FTS5：`mods_fts`（名称/路径/注册 id）与 `workshop_fts`（名称/作者/详情），
  由触发器与主表同步；搜索查询走 `MATCH`，坏索引可整表重建。

### 4.3 新旧映射

| 旧版 | 新版 | 说明 |
| --- | --- | --- |
| `data\pdxnext.sqlite` 的 `settings` 文档 | `settings` 表 | 同名同义；新增值仍整份 JSON |
| `session` 文档（DPAPI 字段） | `session` 表 | 凭据保持 DPAPI 密文 |
| `documents` 表 | `app_state` 表 | 键名沿用旧文档键 |
| `mods` / `playsets` / `playsets_mods` / `playsets_dlcs` | 同名新表 | `gameId` → `game_id`，语义不变 |
| `workshop_items` / `workshop_covers` / `workshop_pages` | 同名新表 | 列名 snake_case |
| `mcp_access_keys` / `mcp_calls` | 同名新表 | 哈希、容量、只记元数据不变 |
| `mcp_change_plans` | 不迁移 | 1.4.10 起停用，只留备份 |
| `meta` 投影/导入标记 | `meta` + `migration_log` | 新版不写官方库，不需要投影标记 |
| Rust `settings.json` | `settings` 表 | 一次性导入，成功后停写 JSON |
| Rust `playsets.json` | `playsets` + `playset_mods` + `playset_dlcs` + `mods` | 一个播放集事务导入 |
| Rust `mcp-calls.jsonl` | `mcp_calls` | 逐行导入，坏行跳过并记录 |
| Rust `mcp-keys.json` | `mcp_access_keys` | 只导入哈希/前缀，不导入明文 |
| Rust `account-session.json` | `app_state('account-session')` | 当前只需「存在」一位，不复制内容 |
| Rust `workshop-cache.json` | `workshop_items` + `workshop_pages` | 按来源/id 拆分 |
| Rust `news-cards.json`、`upload-draft.json`、`workshop-subscriptions.json`、页偏好 | `app_state` | 整份文档 |
| Rust 图片目录 | `image_cache` + 原文件 | 文件不动，索引记录路径/哈希 |
| `achievement-cache/*.json`、DLC 缓存 | `app_state` 命名空间 | 可整份重建的派生缓存 |
| `updates/*` | `updates` 域 | `pending-update.json` 只备份不导入 |

### 4.4 迁移与回滚

- 开始前把现有 JSON/JSONL 复制到 `<data_root>/migration-backup-<时间戳>/`，
  原文件保持不动，直到用户确认。
- 每个域一个事务：解析 → 写入 → 校验计数 → `migration_log(domain, source, sha256, status)`。
  失败整事务回滚，域保持 `failed`，原 JSON 继续可读（只读回退）。
- 幂等：`migration_log` 已有同源同哈希的 `done` 就跳过；同源不同哈希重新导入。
- 迁移完成并留下标记后，调用方停止写 JSON；JSON 只作导入/备份。
- 不迁移任何运行时临时文件、`.part`、`.tmp`、损坏记录；不导入无消费者的
  `updates/pending-update.json`。

### 4.5 缓存、增量扫描与图片

- 有界缓存统一接口 `BoundedCache`：按条目数与权重（字节）双上限，LRU 淘汰，
  命中计数与淘汰计数可观测。
- 增量扫描：记录每个文件 `(size, mtime, hash)`，只重读变化的描述符/元数据；
  文件系统事件（Windows `ReadDirectoryChangesW`）只作为「需要重扫」的信号，
  扫描本身按 `scan_state` 差异执行，事件丢失也能靠下一次全量对比收敛。
- 图片：后台下载到临时文件 → 校验（不是 HTML 错误页、扩展名与魔数一致）→
  原子改名落盘 → 短事务提交索引。索引记录相对路径与内容哈希；
  去重按内容哈希，缺失时重建，孤儿文件按「索引不存在」回收，
  按容量 LRU 清理，离线时回退到已有文件。

## 5. 本机依赖约束（必须记录的偏离）

本轮 Cargo 注册表（rsproxy 镜像）缓存里没有 `moka`，也没有 `notify 8` 需要的
macOS 传递依赖 `objc2-core-services`，离线无法解析。为保持主线可构建：

- 有界缓存改为本项目自带的 LRU 实现（同样的双上限与可观测计数），接口预留
  将来替换为 Moka 的位置。
- 文件监听改为 Windows 原生的 `ReadDirectoryChangesW`（`windows-sys` 已在依赖内），
  语义仍是「事件触发 + 差异扫描」，不改变数据一致性设计。

其它统一存储依赖 `rusqlite 0.43`（bundled SQLite）、`parking_lot 0.12` 均可离线取得。

## 6. 其它线路的接口约定

- **账号线**：`account-session.json` 只导入「存在」这一位到
  `app_state('account-session')`；不复制内容，不读正文。Steam 身份/连接状态不入库。
  `accounts::status/local_session/session_path/clear_local_session` 的外部语义保持不变；
  清除操作同时原子删除标记行与 JSON（若仍在）。数据库接管后 `session_path` 指向库键的
  展示名，或在过渡期继续返回 JSON 路径。
- **更新线**：检查结果、活动传输、就绪包、安装移交、一次性结果分别建表；
  包文件仍在 `<data>/updates/`，库只存元数据与 SHA-256。下载/校验不持写事务，
  校验成功后短事务登记。旧清单 SHA 变化时同一事务使旧就绪包失效。
- **崩溃分析线**：Mod 目录与加载文件仍以文件系统为准，库只提供可选的派生缓存
  （键含 game id、路径、参与文件 size+mtime、Mod 目录 revision）；缓存不可用或损坏时
  直接回退到现有扫描，页面不失败。
- **更新/账号/崩溃线**在接口发布后只读适配，再迁移演练，最后切换写入方；
  切换期间禁止双写。

## 7. 已发布接口（src/store）

入口：

```rust
let store = Store::open(data_root)?;          // <data_root>/pdxnext.sqlite
let repos = store.repos();
let report = migrate_legacy_json(&store, data_root)?;
```

核心类型：`Store`（可克隆，共享一个写线程与读连接池）、`StoreRepos`、
`MigrationReport`/`DomainStatus`、`BoundedCache<K, V>`、`DirectoryWatcher`、
`FileSnapshot`/`changed_files`/`record_files`。

仓储（全部按游戏或键隔离，事务由仓储内部管理）：

- `SettingsRepo`：`load()` / `save(&Value)` / `load_session()` / `save_session(&str)` /
  `clear_session()`。敏感字段（`translation_api_key`、带凭据的 `proxy_url`）
  自动 DPAPI 加密进 `secrets` 表，JSON 里只留空串。
- `DocumentRepo`：`get/put/delete/list(prefix)/measure(prefix)`，落 `app_state`。
- `ModRepo`：`upsert/upsert_many/get/list/search(game, query, limit)/remove/rebuild_search_index`。
- `PlaySetRepo`：`list/get/active/save/create/rename/set_active/delete`。
- `WorkshopRepo`：条目 `upsert/get/list/set_cover/clear_cover_file/list_cover_files/trim/clear`，
  分页 `get_page/set_page/remove_page/trim_pages`，搜索 `search/rebuild_search_index`。
- `McpRepo`：密钥 `insert_key/list_keys/key/find_authenticatable/mark_key_used/
  set_key_enabled/delete_key`，调用 `record_call/recent_calls/call_stats/clear_calls`。
- `ImageRepo`：`upsert/get/find_by_hash/touch/referenced_paths/prune_missing/trim`。
- `ScanRepo`：`get/put/put_many/list(kind)/prune_missing`。
- `UpdateRepo`：`save_check/latest_check/begin_transfer/update_transfer/mark_ready/
  find_ready/record_handoff/push_result/consume_result`。

错误：`StoreError`（`Sqlite/Io/Json/Busy/WorkerClosed/Migration/Invalid`），
`Busy` 可重试，`into_app()` 转成产品 `AppError`。

## 8. 对并线路线的回答

### 账号线

- 唯一的应用自有可变数据 `account-session.json` 只导入「存在」这一位：
  `app_state('account-session') = {"present":true}`。不读正文、不复制内容；
  以后若存凭据必须走 `session` 表 + DPAPI。
- `accounts::status/local_session/session_path/clear_local_session` 的外部语义
  在接入前保持不变；接入时清除操作应同时删除标记行与（若仍在的）JSON，
  删除到 `true`、没有 `false`、目录占位或权限错误返回 `AppError` 且不删除任何东西。
- Steam 身份、进程、连接日志仍是只读瞬时探测，不入库。
- 对 `tests/accounts_identity.rs`、`tests/settings_mcp_diagnostics.rs`：接口本身不改
  现有行为，测试只有在页面切换到新接口时才需要跟着改；迁移测试用隔离数据根。
- 跨进程：GUI 与 `pdxnext-mcp` 可同根。SQLite WAL + 5 秒 busy timeout；
  写都是 `BEGIN IMMEDIATE` 短事务；进程内写线程串行；锁冲突返回可重试错误。
  不需要全局单实例，但安装/更新助手仍按更新线自己的互斥约束。

### 更新线

- 表：`update_checks`（每个清单地址一行）、`update_transfers`（同一时刻只允许一个
  `download`/`verify`）、`update_packages`（按 SHA-256）、`update_handoffs`、
  `update_results`（一次性消费）。
- 清单 SHA 变化时，`save_check` 在同一事务里把该清单的旧就绪包标 `invalid=1`；
  `find_ready(sha)` 只返回仍有效的包。
- 下载/校验不持有写事务；落盘并校验 SHA-256 后再用短事务 `mark_ready`。
- `consume_result()` 在一个事务里选中最早未消费记录并写 `consumed_at`，
  两个进程不会重复展示。
- `manifest_url` 不是明文长期保存：不带凭据的普通 URL 原样存储；含
  userinfo/查询/片段的 URL 以 `sha256:<hex>` 作查询键，完整值用 DPAPI
  密文放在 `secrets`（`updates.manifest.<key>`），读取时解密回填。
  `manifest_key()` 是唯一换算入口，日志只应输出脱敏后的来源。
- `pending-update.json` 只备份不导入；包目录在重算 SHA-256 后才登记。
- 包文件仍在 `<data>/updates/`，库只存元数据；删除前仍按路径前缀约束。

### 崩溃分析线

- Mod 目录与加载文件仍以文件系统为准（数据库不是唯一副本）；一次分析内的快照
  由 `mods::scan_mods` + `games::loadfile` 生成，revision 可用参与文件的
  `(path, size, mtime)` 列表哈希，`ScanRepo` 记录同一组值用于增量比较。
- 崩溃分析结果默认保持内存可丢弃；需要持久化时用 `DocumentRepo` 的
  `crash/<game>/<key>` 命名空间，键包含游戏、记录目录/压缩包路径、
  参与文件 size+mtime 与 Mod 目录 revision。
- 压缩包条目列表可作为派生缓存：键 `crash-zip/<sha256(path+size+mtime)>`，
  值 JSON；命中失败或库不可用就直接重新列 ZIP，页面不失败。
- 只读 API 形状：按游戏查询的键前缀 + `DocumentRepo::get`，没有分页需求；
  所有读取失败都降级为文件系统扫描。
