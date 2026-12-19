# Store Repository 用法与接入约定

统一存储入口在 `src/store`，库文件是 `<data_root>/pdxnext.sqlite`。
本页是给各业务线的接口样例；字段/表细节见 `DATABASE-RESEARCH.md`。

## 基本约定

```rust
let store = pdxnext_rust::store::Store::open(pdxnext_rust::paths::data_root())?;
let repos = store.repos();
```

- `Store` 可克隆，所有克隆共享一个后台写线程和读连接池。
- 写都是短事务（`BEGIN IMMEDIATE`）；业务闭包里不要再做网络、下载或大文件拷贝。
- GUI 与 `pdxnext-mcp` 可以同时打开同一数据根：SQLite WAL + 5 秒 busy timeout，
  锁冲突返回可重试错误（`StoreError::Busy`）。
- **UI 线程禁止同步 IO**：页面只拿内存快照或 `BoundedCache`；
  `repos.*` 调用放到后台任务，结果带回 UI 时按 generation/token 丢弃过期值。
- 旧 JSON 只在迁移时读一次；迁移成功并留下标记后，各线必须停止写 JSON（禁止双写）。
- 图片、安装包等二进制仍放磁盘，库里只存相对路径、哈希、尺寸和访问时间。

## 迁移

由主线在启动早期、后台执行一次：

```rust
let report = pdxnext_rust::store::migrate::migrate_legacy_json(&store, &data_root)?;
if report.all_done() {
    // 各线切换到 StoreRepos；此后不再写 JSON。
} else {
    for failed in report.failed() {
        // 保留原 JSON，只读回退，下次启动重试。
    }
}
```

原文件会先复制到 `migration-backup-<时间戳>/`，导入本身按域事务执行：
失败整域回滚，成功写 `migration_log`，重复执行按源文件 SHA-256 跳过。

## 设置 / 偏好 / 窗口状态

```rust
let settings = repos.settings.load()?;           // Option<serde_json::Value>
repos.settings.save(&settings_value)?;            // 敏感字段自动 DPAPI
let mode = repos.settings.appearance_mode()?;     // system / light / dark
repos.settings.set_appearance_mode("dark")?;      // 单事务读改写

// GPUI 性能：模型由设置线拥有，Store 只原子读写 settings.performance 子树
let performance = repos.settings.performance()?;         // settings::PerformanceSettings
repos.settings.save_performance(&performance)?;          // 只替换该子树
let high = repos.settings.set_performance_preset(PerformancePreset::High)?;
let back = repos.settings.reset_performance()?;          // 删除子树，回到默认

// 其它整份文档（草稿、订阅镜像、页偏好、派生缓存）
repos.documents.put("news-cards", &json)?;
let news = repos.documents.get("news-cards")?;
repos.documents.delete("news-cards")?;
let keys = repos.documents.list("achievement-cache/")?;
```

- `translation_api_key` 与带凭据的 `proxy_url` 不会以明文落库；
  读取时 `load()` 自动解密回填。
- 会话文档用 `load_session/save_session/clear_session`；凭据必须是 DPAPI 密文。
- 性能模型与字段由 `src/settings/performance.rs` 定义（`preset`、
  `foreground_fps`、`background_fps`、`memory_mb`、`download_concurrency`、
  暂停/节能开关、图片质量、动效速度与各界面动效开关），Store 不重复定义。
- `performance()` 读取主设置文档的 `performance` 对象并归一化；缺失或损坏
  回退默认值。`save_performance()` 在单个写事务里只替换该子树，其它设置与
  DPAPI 凭据保留；`reset_performance()` 删除该子树。
- 保存后若要 `current_performance()` 的消费者立即生效，调用
  `publish_performance(&saved)` 或重新执行 `SettingsStore::load()`。

## 自定义主题

```rust
let themes = repos.themes;
let theme = themes.create("Ocean", ThemeMode::Dark, colors)?;  // 生成 id
let all = themes.list()?;                                      // 跳过损坏行
let one = themes.get(&theme.id)?;
let saved = themes.upsert(&edited)?;                            // 校验并规范化
themes.select(Some(&saved.id))?;                                // 只持久化 id
let current = themes.selected()?;                               // 缺失/损坏 -> None
themes.delete(&saved.id)?;                                      // 当前项同事务清空选择
```

- 颜色只接受 `#rgb` / `#rgba` / `#rrggbb` / `#rrggbbaa`，统一转小写；
  token 名为小写 `[a-z0-9_-]`，最长 64。
- `theme_selection` 单行只存当前自定义主题 id；`NULL` 表示没有自定义覆盖，
  UI 继续用 `AppSettings.theme` 的内置主题。删除当前主题、id 悬空或行损坏时
  `selected()` 返回 `None`，不删除其它数据；`selected_id()` 仍可看到悬空 id
  供诊断。

## 游戏库 / Mod / 播放集

```rust
// Mod 库
repos.mods.upsert(&entry)?;
repos.mods.upsert_many(&entries)?;                // 单事务批量
let all = repos.mods.list("ck3")?;
let hits = repos.mods.search("ck3", "graphics", 50)?; // FTS5
let count = repos.mods.count("ck3")?;

// 播放集
let list = repos.playsets.list("ck3")?;
let active = repos.playsets.active("ck3")?;
repos.playsets.save(&playset)?;                   // 行 + mod 顺序 + DLC 一个事务
repos.playsets.set_active("ck3", "ps-1")?;
let copy = repos.playsets.duplicate("ck3", "ps-1", "Copy")?;
repos.playsets.rename("ck3", "ps-1", "Renamed")?;
repos.playsets.delete("ck3", "ps-1")?;            // 激活中的播放集拒绝删除
```

## 创意工坊

```rust
repos.workshop.upsert(&row)?;                     // None 字段保留旧值
let row = repos.workshop.get("steam", "123")?;
let list = repos.workshop.list("steam", Some("ck3"), 200)?;
repos.workshop.set_cover("steam", "123", "cover.jpg", Some(url), fetched_at)?;
repos.workshop.trim(2000)?;                       // 按 fetched_at LRU

repos.workshop.set_page("123", fetched_at, &payload)?;
let page = repos.workshop.get_page("123")?;
repos.workshop.trim_pages(500)?;
let hits = repos.workshop.search("graphics", 50)?;
```

封面文件仍由工坊线下载和校验；库只记文件名，文件丢失时用
`clear_cover_file` 清账并重建。

## MCP

```rust
repos.mcp.insert_key(&key)?;                      // 只存 SHA-256 与前缀
let keys = repos.mcp.list_keys()?;
let candidate = repos.mcp.find_authenticatable(&hash)?; // 调用方做固定时间比较
repos.mcp.mark_key_used(&id)?;

let id = repos.mcp.record_call(&record, 500)?;    // 追加并裁剪
let recent = repos.mcp.recent_calls(20)?;
let (total, success) = repos.mcp.call_stats()?;
```

## 更新

```rust
repos.updates.save_check(&check)?;                // SHA 变化同事务使旧包失效
let last = repos.updates.latest_check(&manifest_url)?;

repos.updates.begin_transfer(&id, &manifest_url, &sha, Some(version), &part, &target, total)?;
let active = repos.updates.active_transfer()?;    // 启动时恢复/清理未完成传输
repos.updates.update_transfer(&id, received, total, "verify")?;
repos.updates.fail_transfer(&id, "failed", "checksum mismatch")?; // 或 "cancelled"
// 校验 SHA-256 通过后：
repos.updates.mark_ready(&sha, &manifest_url, Some(version), &path, bytes)?;
let ready = repos.updates.find_ready(&sha)?;
let packages = repos.updates.packages_for(&manifest_url)?; // 核对磁盘文件
let dropped = repos.updates.invalidate_package(&sha, "file missing")?; // 返回待删路径
let removed = repos.updates.remove_package(&sha)?;

repos.updates.record_handoff(&sha, "perUser", true)?;
repos.updates.push_result(true, "installed 1.2.3")?;
let preview = repos.updates.latest_unconsumed_result()?; // 只读预览
if let Some((ok, detail)) = repos.updates.consume_result()? {
    // 恰好展示一次
}
```

下载和校验不得持有写事务；包路径删除前仍要确认位于 `<data>/updates/`。
`active_transfer()` 只返回 `download`/`verify`；`failed`/`cancelled`/`ready` 不再活跃。
失败的检查保留上一次成功的清单字段，只更新 `status` 与 `last_error`。
带凭据（`?`、`@`、`#`）的清单 URL 由 `manifest_key()` 转成稳定键，完整值以
DPAPI 密文入库；调用方仍传完整 URL，读接口会解密回填。日志只输出脱敏来源。

## 账号

```rust
// 只关心“有没有本地会话标记”，不读内容。
let present = repos.documents.get("account-session")?.is_some();
repos.documents.delete("account-session")?;      // 清除标记（幂等）
```

`accounts::status/local_session/session_path/clear_local_session` 的外部语义保持不变；
Steam 身份、进程和连接日志仍是只读瞬时探测，不入库。

## 崩溃分析 / 派生缓存

```rust
// 分析结果只做可丢弃缓存，键含 game、路径、size+mtime、Mod 目录 revision。
let key = format!("crash/{game}/{record_hash}");
if let Some(json) = repos.documents.get(&key)? { /* 反序列化命中 */ }
repos.documents.put(&key, &json)?;

// ZIP 条目索引。
let zip_key = format!("crash-zip/{digest}");
```

缓存缺失或损坏时直接重新扫描文件系统，页面不失败。

## 图片索引

```rust
repos.images.upsert(&record)?;                    // 先原子落盘，再登记
let hit = repos.images.get(&key)?;
repos.images.touch(&key)?;

let existing = /* 枚举缓存目录里的相对路径 */;
let report = repos.images.reconcile(&existing)?;  // 删失效行，报未登记文件
repos.images.trim(5_000)?;
```

`untracked_files` 由调用方校验后重建索引或当孤儿回收；绝不删除用户原图。

## 增量扫描

```rust
let watcher = pdxnext_rust::store::watch::DirectoryWatcher::watch(&mod_dirs)?;
if let Some(signal) = watcher.recv_batch(std::time::Duration::from_millis(250)) {
    let files = /* 枚举 signal.root 下的候选文件 */;
    let changed = pdxnext_rust::store::watch::changed_files(&store, "mods", &files)?;
    // 只重读 changed；处理完再 record_files。
    pdxnext_rust::store::watch::record_files(&store, "mods", &files)?;
}
```

## 创作项目（Mod Studio）

```rust
// account_id 必须是稳定 id（SteamID64 / Paradox 用户 id），不是昵称。
let project = repos.studio.bind_project("ck3", "steam:7656...", &project_dir, "Demo")?;
// 同一目录换账号会报错；只有显式 CAS 才能重绑：
let moved = repos.studio.rebind_project("ck3", &project_dir, "steam:7656...", "steam:7656...")?;

repos.studio.record_files(&project.project_id, &fingerprints)?;
let changed = repos.studio.changed_files(&project.project_id, &current_files)?;
let revision = repos.studio.project_fingerprint(&project.project_id)?;

repos.studio.record_publication(&project.project_id, Some("123"), "publish", "published", None)?;
let history = repos.studio.publications(&project.project_id, 20)?;

let snapshot = repos.studio.register_snapshot(&project.project_id, &path, &hash, Some(bytes), true)?;
let task = repos.studio.enqueue_restore(&project.project_id, snapshot, &target, "idem-key")?;
if repos.studio.claim_restore(task.id)? {
    let ok = restore_files(&task)?;
    repos.studio.finish_restore(task.id, ok, None)?;
}

// 自定义备份目录 / 自动恢复（默认关闭）
let mut prefs = repos.studio.preferences()?;
prefs.backup_dir = Some(backup_dir);
prefs.auto_restore = false;
repos.studio.set_preferences(&prefs)?;

// 旧 sidecar 幂等导入（成功后停写 JSON）
let imported = repos.studio.import_sidecar("ck3", "steam:7656...", &project_dir, "Demo")?;
```

- 同一 `(game_id, project_path)` 只能绑定一个账号；跨账号只允许显式
  `rebind_project`，且必须带 expected account。
- 恢复任务按 `idempotency_key` 去重，最多 5 次；`claim_restore` 原子占用，
  `finish_restore` 只有 running 状态能结束。
- 快照文件在磁盘，库里只有路径、指纹、字节数和验证时间；恢复前调用方仍要
  校验路径与指纹。
- 所有调用放后台任务，UI 线程只拿结果。

## 成就

```rust
let scope = AchievementScope::new("ck3", "steam:7656..."); // 稳定账号 id

// 存档选择偏好（每游戏每用户一条）
repos.achievements.select_save(&scope, "save-key", Some(path))?;
let selected = repos.achievements.selected_save(&scope)?;

// 解锁/进度（按 game + account + achievement 隔离）
repos.achievements.record_progress(&scope, "ach-id", true, Some(unix_ts), None)?;
let progress = repos.achievements.progress(&scope)?;

// 解析缓存：三个指纹任一变化就是不同的键，自然失效。
let key = ParseCacheKey {
    save_fingerprint: save_hash,
    script_version: script_hash,
    parser_version: PARSER_VERSION.to_string(),
};
if let Some(parsed) = repos.achievements.cache_get(&scope, &key)? {
    // 命中
} else {
    let parsed = parse_save()?;
    repos.achievements.cache_put(&scope, &key, &parsed)?;
}

repos.achievements.cache_invalidate(&scope, &key)?;
repos.achievements.cache_invalidate_save(&scope, &save_hash)?;
repos.achievements.cache_invalidate_scope(&scope)?;
repos.achievements.cache_trim(2_000)?;
```

- `account_id` 必须是稳定 id，不能是昵称；不同游戏、不同账号的同名成就互不影响。
- 缓存失效靠键本身（parser/script/save 指纹），只有明确知道整批过期时才用
  `cache_invalidate_*`。
- `achievement-cache/*.json` 旧目录仍由一次性迁移导入 `app_state`，
  业务线解析后可按新仓储落库并停写 JSON。
