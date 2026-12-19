# 官方播放集只读适配与写时复制（方案 C）

> 旧版基线：`G:/Work/paradox启动器`。新版只读官方库，所有编辑写进自己的
> `pdxnext.sqlite`。旧版已有同类实现，本页只记录入口、差异和已发布接口。

## 1. 旧版入口与行为

| 旧入口 | 文件 | 行为 |
| --- | --- | --- |
| `PlaySetRepository` | `src/PdxLauncher.Core/Playsets/PlaySetRepository.cs` | 直接读写 `<gameDataDir>\launcher-v2.sqlite`，写前备份 `.pdxnext.bak`，进程内写闸 + 事务。 |
| `PlaySetRepositoryRouter` | `src/PdxLauncher.App/Services/PlaySetRepositoryRouter.cs` | 按格式路由：EU5 `playsets.json`、CS2 `playset_config.json`、其余 sqlite；官方库缺失时按官方 JSON 兜底，再不行用自有库。 |
| `LauncherDbProjector` | `src/PdxLauncher.Core/Playsets/LauncherDbProjector.cs` | 官方库与自有库双向搬运，自有库改动会投射回官方库。 |
| `PlaySetEditor.VerifySqliteStoreAsync` | `src/PdxLauncher.App/Services/PlaySetEditor.cs` | 写后按前后指纹核对官方库。 |
| `OwnDatabasePlaySetRepository` | `src/PdxLauncher.Core/Playsets/OwnDatabasePlaySetRepository.cs` | 官方库缺席时的自有库实现。 |

旧版因此有三类风险：我们会写官方库；官方库与自有库可能互相覆盖；
「库不存在 / 打不开 / 空库」在部分路径上都会被当成「没有播放集」。

## 2. 新版方案 C 的边界

1. **官方快照**：`OfficialDb` 只读打开官方库，读取当前播放集、Mod、DLC、
   顺序、启用态和缺失引用，生成指纹后缓存进 `official_snapshots`。
2. **本地当前播放集**：`playsets` / `playset_mods` / `playset_dlcs`，含
   `origin`、`official_id`、`official_fingerprint`、`conflict`、`conflict_json`。
   编辑官方播放集时复制一份（写时复制），官方库不再被写。
3. **实际加载配置**：游戏自己的 `dlc_load.json` / `content_load.json` /
   `playsets.json` / `playset_config.json`。启动前用 `launch_sessions`
   保存快照，必要时恢复。

官方库永远以 `SQLITE_OPEN_READONLY` 打开，只执行 `SELECT`。

## 3. 表结构兼容性（本机实测）

只读检查本机三款游戏的 `launcher-v2.sqlite`：

- CK3、Victoria 3 有 `playsets_dlcs`；Stellaris **没有**。
- `mods` 列数不同（CK3/V3 含 `descriptionPdx`、`remoteSteamUserId` 等，
  Stellaris 没有）。
- `playsets` 列也不同（`lastServerChecksum` 仅 Stellaris，
  `coverImagePath` 仅 CK3/V3）。

所以适配器一律 `SELECT *`，按列名存在性读取：

```text
playsets:      id, name, isActive, loadOrder, createdOn/createdDate, updatedOn/timeUpdated
mods:          id, displayName/name, gameRegistryId, steamId/remoteSteamId,
               dirPath/repositoryPath, archivePath
playsets_mods: playsetId/playSetId, modId, enabled, position
playsets_dlcs: playsetId/playSetId, dlcId, enabled   (表可能不存在)
```

## 4. 接口

```rust
use pdxnext_rust::store::{OfficialDb, OfficialDbStatus, Store};

let official = OfficialDb::for_game_data_dir(&game.user_data_dir);
let snapshot = official.snapshot(&game.id)?;   // 永不写官方库
match snapshot.status {
    OfficialDbStatus::Ready => {
        store.repos().official_snapshots.save(&snapshot)?;
        let imported = store
            .repos()
            .playsets
            .import_official(&snapshot, "official-playset-id", None)?;
    }
    OfficialDbStatus::Missing
    | OfficialDbStatus::Unreadable
    | OfficialDbStatus::Empty => {
        // 只更新状态；上一次 Ready 的 payload 保留。
        store.repos().official_snapshots.save(&snapshot)?;
    }
}
```

`import_official` 返回 `OfficialImportOutcome`：

- `Imported`：第一次复制，`playsets.origin = 'official'`。
- `Unchanged`：官方指纹与本地基线相同。
- `Conflict`：官方已变化；本地副本保留并标记 `conflict = 1`，
  官方版本存在 `conflict_json`，不覆盖用户改动。

其它接口：

- `official_snapshots.latest(game)`：状态 + 最后一次 Ready 的 payload；
  `snapshot(game)` 只解析 Ready 内容。
- `playsets.history(game, limit)` / `record_history(...)`：导入、冲突、
  激活、恢复等审计记录。
- `playsets.rules(game)` / `set_rules(game, json)`：每游戏规则文档。
- `playsets.begin_launch_session(...)` / `latest_launch_session(game)` /
  `mark_launch_session_restored(id)`：启动前快照与一次性恢复。
- `playsets.set_active(game, id)`：每游戏唯一激活项（本地副本）。

## 5. 错误与数据保护

- 官方库缺失：`Missing`；上一次快照和本地播放集保持不动。
- 官方库打不开/被锁/损坏：`Unreadable(error)`；同样不清空。
- 官方库能开但没有 `playsets` 表：`Empty`；同样不清空。
- 只有 `Ready` 才替换缓存 payload；`last_ready_at` 记录最后一次可用时间。
- 所有本地写操作走自己的事务；官方库零写入，因此不需要官方库上的锁。
- 官方项缺失（`playsets_mods.modId` 不在 `mods`）保留在快照和本地副本里，
  同时列进 `missing_mods`，由页面决定提示或跳过。

## 6. 未完成

- `AppView` 尚未持有共享 `Store`，页面还没有切到真实读写。
- 官方快照默认不自动轮询；刷新时机由播放集页面决定。
- 本页新增代码尚未编译：只有新主线 `01a2880b-b604-74d1-89d5-a340a4a494fd`
  可在单一 target 上串行 `-j2` 构建测试。
