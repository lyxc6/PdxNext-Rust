# 三页数据需求简报（游戏库 / 播放集 / Mod 库）

面向数据库负责人：本线负责 `page_library`、`page_playsets`、`page_mod_library`
（`src/ui/pages/mod.rs`）。以下只描述现有数据读写、查询与一致性需求，供接口设计；
不提议另建库，也不要求双写。

## 0. 存储决策（最新，覆盖此前方案）

- 应用自有结构化持久数据统一 SQLite：偏好、窗口状态、播放集、持久缓存索引、
  草稿、调用记录。现有 JSON / JSONL 只做一次性安全导入与备份，成功后停止双写。
- 外部游戏 / Steam 格式、导入导出协议保持不变；敏感凭据只以 DPAPI 密文入库。
- 图片缓存：SQLite 记录来源、相对路径、内容哈希、尺寸、字节数、验证信息与
  访问时间；原图 / 缩略图仍为磁盘文件，内存使用有界热缓存。
- 本线只通过数据库负责人的统一接口接入，不自行改表；表结构、迁移和查询 API
  由数据库负责人发布。

## 1. 现有存储与事实来源

| 数据 | 位置 | 所有者 | 说明 |
| --- | --- | --- | --- |
| 播放集定义 | 现为 `<data_root>/playsets.json`，目标 SQLite | `PlaySetService`（`src/playsets/mod.rs:1`） | 一次性导入后停写 JSON；未知顶层字段需在导入时保留或备份 |
| 应用设置 | 现为 `SettingsStore`，目标 SQLite | `AppSettings` | 含 `selected_game_id`、`ui_motion`、`compact_lists` 等 |
| 游戏启用与顺序 | 游戏加载文件（各游戏格式） | `games::loadfile` | 由 `apply_playset` 写入；带 revision |
| Mod 元数据 | `.mod` 描述符 | `mods` / `repair` | 路径、版本、支持版本、工坊 ID、缩略图 |
| 工坊缓存 | 现为 `workshop-cache.json` + 图片；目标 SQLite 索引 + 磁盘图片 | 工坊线 | 本线只读，按 `app_id` 分桶；图片走有界热缓存 |
| 游戏发现 | Steam 库 + 独立安装目录 | `games` | 只读；当前游戏 id 持久化在设置 |

现有写入均为“临时文件 + 原子替换”，带期望 revision 校验
（`src/games/fs_util.rs:380` `atomic_write`），失败保留备份。

## 2. 实体与关键字段

- `GameInstallation`：`id`、`display_name`、`install_root`、`version`、
  `raw_version`、`support`、`capabilities`、`app_id`、发现来源。
- `ModEntry`：`id`、`name`、`path`、`source`、`version`、`supported_version`、
  `enabled`、`workshop_id`、`thumbnail_path`、`size_bytes`、`tags`、
  `description`、`warning`。
- `PlaySet`：`id`、`game_id`、`name`、`active`、`updated_at`、
  `mods[] { mod_id, enabled, position }`。
- 加载文件文档：`revision`、启用条目及顺序。
- 设置：`selected_game_id`、`ui_motion`、`compact_lists`、字体/缩放等。

## 3. 各页读取需求

- 游戏库：全部已发现游戏；按搜索词（名称 / id / 版本）与
  `All | Full | LaunchOnly` 过滤（`filtered_games`，`src/ui/shell/mod.rs:2024`）；
  当前游戏标记；选中项预览（单击不改当前游戏）；安装目录存在性与能力。
- 播放集：当前游戏的全部播放集；选中集合详情；该游戏的活动集合
  （`get_active_for_game`，`src/playsets/mod.rs:234`）；候选 Mod 来自 Mod 库
  快照；加载文件预览。
- Mod 库：当前游戏全部 Mod；搜索（名称、id、来源标签、版本、支持版本、
  工坊 ID、标签）、`All | Enabled | Disabled` 过滤、三种排序
  （名称 / 已启用优先 / 占用大小，稳定按 id 次序，`filtered_mods`，
  `src/ui/shell/mod.rs:1892`）；选中行；批量集合；本地/工坊缩略图；
  每个 Mod 属于哪些播放集的注解。

## 4. 各页写入需求

- 游戏库：只写 `selected_game_id`。切游戏后必须整体换绑上下文（清空 Mod 派生
  状态、选中、批量、筛选、排序、成就/存档/崩溃页状态），
  `set_active_game`（`src/ui/shell/mod.rs:766`）。失败时保持原游戏。
- 播放集：创建 / 重命名 / 删除 / 复制 / 导入 / 导出；加/移 Mod；单条与批量
  启停；上移/下移/指定序号；自动排序（预览 → 应用 → 撤销）；激活（写加载文件，
  并保证该游戏活动集合唯一，`src/playsets/mod.rs:701`）。
- Mod 库：单条与批量启停（写加载文件，并同步活动播放集
  `reconcile_active_mods`，`src/playsets/mod.rs:439`）；路径修复（写 `.mod`
  描述符）；加入播放集。

## 5. 一致性与并发不变量

- 每个 `game_id` 最多一个 `active` 播放集；`PlaySet.id` 全局唯一；
  集合内 `mod_id` 不重复；`position` 连续 `0..n-1`。
- 写序列：读 revision → 校验 → 写游戏加载文件（原子）→ 写 `playsets.json`
  （原子）→ 更新内存；加载文件写失败必须回滚活动标记
  （`restore_active_set`，`src/playsets/mod.rs:478`）。
- revision 不匹配返回 `Conflict`，UI 提示重新加载，不得覆盖。
- 删除活动集合前必须先取消激活或阻止删除。
- 只读模式（`product_read_only` / `config_read_only`）下所有写操作禁用。
- 多进程：现为进程内 `Mutex`（`src/playsets/mod.rs:64`）+ 写前 revision 比较；
  改用 SQLite 后需明确 busy timeout / 重试与跨进程一致性。
- 缓存失效：工坊缓存按 `(路径, mtime, len)`；缩略图按
  `(game_id, mod_id, path 指纹)`；切游戏必须清空所有派生缓存，避免串游戏。
- 错误需保留类型（`Io` / `Conflict` / `InvalidData` / `NotFound` /
  `Unsupported`），页面分别呈现重试、重载或禁用。

## 6. 数据规模与性能口径

- 游戏 1–10；Mod 数百到数千；每游戏播放集 1–数十，每集合 0–数百 Mod。
- 页面渲染不得做磁盘 IO、注册表读取或全量克隆排序；当前
  `filtered_mods` 每帧克隆并排序，需要缓存或索引。
- 读操作放后台执行器，写操作串行并回到主线程应用；切换/过滤应保持在帧预算内。
- 虚拟列表行高与视口高度必须同源（含 `compact_lists`、密度、自定义字号、缩放）。

## 7. 迁移与兼容

- `playsets.json` 已有 `version: 1`，一次性导入时必须映射全部业务字段，未知
  字段保留在备份中。
- 导入成功后不得再写旧 JSON / JSONL；失败时保留旧文件并继续可读，避免数据丢失。
- SQLite 迁移需可回滚，并在导入前后校验记录数、活动集合唯一性与顺序。
- 导入旧版播放集 JSON（`displayName` / `steamId` / `pdxId` / `enabled` /
  `position`）。
- 加载文件格式 `v0` 缺路径只告警、不得清空 `enabled_mods`。
- 新旧存储只能有一个写者；迁移必须一次性、可回滚，禁止长期双写。

## 8. 需要数据库负责人确认

1. 统一库内的表边界与访问层接口（播放集、设置、缓存索引、草稿、调用记录）。
2. SQLite 并发模型：WAL、busy timeout、单实例限制还是 revision 冲突重试？
3. 是否提供增量查询/订阅，还是页面每次拉全量快照？
4. 版本迁移与备份策略、失败回滚边界；JSON 导入的字段映射与未知字段处理。
5. 缓存索引的验证字段（内容哈希、尺寸、mtime）与失效/清理策略。
6. 敏感数据（DPAPI 密文）的读写封装由谁提供，页面侧是否完全不可见？

## 9. 源码依据

- `src/playsets/mod.rs`：存储、revision、`mutate`、`sync_active`、
  `reconcile_active_mods`、`restore_active_set`、导出。
- `src/games/fs_util.rs:380`：原子写与 revision 校验。
- `src/games/loadfile.rs`：加载文件读写与 revision。
- `src/ui/shell/mod.rs:766`：切游戏换绑；`:1892` Mod 查询排序；
  `:2024` 游戏查询；`:1578` 播放集重载。
- `src/ui/pages/mod.rs`：三页读取、过滤、选择和写操作入口。

## 10. 接入映射（等统一服务接口）

数据库层已发布 `Store` / `StoreRepos`（`src/store/mod.rs:162`）与各仓储；
`src/ui/shell/mod.rs` 的 `AppView` 尚未持有 `Store`，也没有共享图片/扫描
服务，因此本线暂不直接调用仓储（避免 UI 线程同步 IO 与双写）。

需要的服务接口与页面消费点：

| 页面能力 | 仓储 | 需要的服务形态 |
| --- | --- | --- |
| 当前游戏与偏好 | `SettingsRepo` | 读取整份设置；切游戏单键写入并返回规范化副本 |
| 游戏发现增量扫描 | `ScanRepo` + `DirectoryWatcher` | 后台扫描 Steam/独立目录，变更只重读差异，UI 收快照 |
| Mod 索引增量扫描 | `ModRepo` + `ScanRepo` | 后台扫描描述符与工坊目录，按 `(size, mtime, hash)` 只读变化 |
| Mod 搜索/筛选/排序 | `ModRepo::search` | 按游戏与查询返回分页行，避免每帧克隆排序 |
| 播放集列表/编辑/激活 | `PlaySetRepo` | 列表、按 id、活动项、保存/创建/重命名/删除、激活 |
| 播放集与 Mod 注解 | `PlaySetRepo` + `ModRepo` | 一次查询返回 Mod 所属集合，不逐行线性搜索 |
| Mod / 游戏封面缩略图 | `ImageRepo` + 磁盘文件 | 共享图片服务：按内容哈希查询，命中读文件，未命中后台生成后登记 |
| 工坊缓存行 | `WorkshopRepo` | 按游戏读取缓存行，离线回退 |

页面不会直接打开数据库或写文件；以上能力都应经一个 UI 服务 facade 在后台
执行器上调用，再把结果交回 `AppView`。所有列表行高、选中、批量与排序状态
保持现有业务语义。
