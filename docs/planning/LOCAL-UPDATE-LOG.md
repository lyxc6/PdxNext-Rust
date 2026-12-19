# 本地更新日志（PdxNext-Rust）

本文件记录本地工作区的近期状态与回退点，不进入产品源码。每条按
「已验证 / 源码改动 / 在途需求」区分；没有证据的项不写成完成。
时间为本机时间（+08:00）。

## 2026-12-19 11:52（+08:00）本地回退点与近期状态

### 回退点

- HEAD：`main` @ `15394ba71e32cbfbb63f035684bb9df91b5bf7ac`。
  `git` 在沙箱内不可用，此值读取自 `.git/HEAD`（`ref: refs/heads/main`）与 `.git/refs/heads/main`，未改动 Git 索引。
- `src` 快照（本轮回退点）：
  - `local-artifacts/src-snapshot-20261219-114749`
    - 124 文件，3,897,622 字节，清单 SHA256 `9A2BBA6558B18745E660C0ACDD0E6FCF140C8B1E479D135321413E5131F8119F`。
    - 完整性：`Snapshot OK: 124 files verified.`
  - `local-artifacts/src-snapshot-20261219-115228`（写本日志前的最新点）
    - 124 文件，3,909,528 字节，清单 SHA256 `903DAFDDCE0862C106787EB3079DFFA0D57458086BD3A91A3DE9BCAED6859335`。
    - 并发编辑仍在进行，此点也可能已被后续改动超越。
- 全项目输入备份：`local-artifacts/project-backup-20261219-115004`
  - `tree/` 内 1267 文件，5,314,019 字节，清单 SHA256 `453B8F90E52D69A42B56891E7FB65A99A517FF630CD4DF6DC8AA9EE9D73F0F31`。
  - 完整性：`Snapshot OK: 1267 files verified.`
- 不完整目录：`local-artifacts/project-backup-20261219-114926`。
  首次运行因 PowerShell 格式化解析错误中止，没有 `BACKUP-INFO.txt`。递归删除被自动审查拒绝，未删除，也不作为回退点。

### 备份覆盖范围

- 包含：`AGENTS.md`、`README.md`、`Cargo.toml`、`Cargo.lock`、`.gitignore`、`.codex/config.toml`、
  `src/`、`tests/`、`scripts/`、`docs/`、`examples/`、`fixtures/`、`installer/`（源码部分）。
- 排除：`.git`、`target`、`dist`、`local-artifacts`、`.test-data-*`、`evidence`、
  `installer/payload`、`installer/target`、`*.log`、`*.tmp`、`*.pid`、`mcp-calls.jsonl`、`playsets.json`、
  `.env*`、`*.pem`、`*.key`、`*.pfx`、`*.p12`、`*.jks`、`*.keystore`、`id_rsa*`、`id_ed25519*`、`*.secret`。
- 运行时校验：备份清单完整；与源树比对时，被排除的 `installer/payload`、`installer/target` 与 `*.log`
  会显示为「源树多出」，属预期，不是备份缺漏。

### 已验证

- 两份 `src` 快照与一份全项目备份的清单哈希全部可复算，快照内部一致。
- 隔离试恢复：`local-artifacts/restore-trial-20261219-115148`。
  - `src/ui/pages/settings.rs`：损坏态 `DDF9B37F…5BB2` → 恢复 `80B5F36050C0B05AE2E3586B1B98A910173A97DE3453DF2F9D6A0A11F21CC7D9`，与清单一致。
  - `src/assets/pdxnext.ico`：损坏态 `A852248E…34E5` → 恢复 `04D52C4B7B16548C54A92D580D344FAD602F04809729142A2649547F945511F5`，与清单一致。
  - 恢复只在临时目标树执行，当前工作树未被覆盖。
- 工坊页面源码核查（只读）：
  - `src/ui/pages/workshop/render.rs`：`gallery_layout`（第 26–34 行）封面高度为 `cell * 0.64`，夹在 120–190。
  - 第 1679 行画廊使用 `ObjectFit::Cover`（裁图）。
  - 只有详情封面（第 916 行）与相册图（第 1240 行）使用 `ObjectFit::Contain`。
  - `cover_frame`（第 1849 行）只做 `Cover`/`Contain` 与占位，没有模糊补边代码；在 `render.rs` 搜索 `blur`/`edge`/`backdrop` 无结果。
  - B1 的「方形 Contain + 模糊补边」未落地；当前是 Gallery Cover，详情/相册 Contain。
  - 在线与已安装隔离：`Scope::{Online, Installed}`，`Scope::Installed.local()` 为真，`src/ui/pages/workshop/mod.rs` 的
    `only_the_installed_scope_uses_local_items` 覆盖此行为。
  - 骨架：`gpui_kit::component::skeleton::Skeleton` 已用于首屏骨架（`loading_bone`）与封面占位。
  - 列表固定 30 条：浏览 URL 使用 `num_per_page=30`（`src/workshop/online.rs`）。
  - 评论未双语：评论请求固定 `l=english`（`src/workshop/online.rs:190`），界面标签本地化，正文只有英文源。

### 源码改动

- 本任务没有修改产品源码（`src/` 未由我写入），也没有运行 Cargo。
- 观察到外部并发改动（未覆盖、未回滚）：
  - `src/achievements/mod.rs` 在 `src-snapshot-20261219-114749` 之后变化（`D02F88BD…8628` → `4CEDC974…EDCF`）。
  - `src/ui/pages/achievements.rs` 在 `project-backup-20261219-115004` 之后变化（`A0B49ADA…A870` → `6789DAEB…15B2`）。
  - `local-artifacts/` 中 11:22–11:46 仍有 `settings-next.rs`、`rustfmt-*.out`、`home_page.edit.rs`、`home-handoff.edit.md`
    等文件写入，说明有并行工作在进行。

### 在途需求

- 工坊 B1：方形封面使用 Contain 并以模糊图补边，尚未实现。
- 工坊评论双语显示，尚未实现（当前只取英文）。
- Victoria 3 工坊订阅接口修复尚未复测。
- 工坊实机发布未执行（需要明确授权的测试条目）。
- 成就页面级 GUI 交互（搜索、筛选、切游戏、滚动、窄窗）未实测。
- 主题解析：`src/ui/home.rs` 仍以平铺字符串切分猜资源键，需改为嵌套键精确解析。
- 分层迁移（`docs/design/SOURCE-LAYOUT.md`）仍为约定草案，尚未按阶段实施。
- 编码事故的剩余修复：`local-artifacts/recovery-report.txt` 仍记录 `saves.rs` 的候选替换符问题。

### 编码事故

- 依据 `local-artifacts/damaged-files.txt`，受损文件 14 个：
  `ui/pages/mod.rs` 226、`ui/pages/saves.rs` 127、`ui/pages/settings.rs` 92、`ui/pages/diagnostics.rs` 75、
  `ui/pages/achievements.rs` 63、`ui/pages/workshop/render.rs` 61、`ui/pages/dlc.rs` 51、`ui/pages/mcp.rs` 48、
  `ui/pages/updates.rs` 40、`ui/pages/crash.rs` 39、`ui/pages/home_page.rs` 32、`ui/pages/accounts.rs` 31、
  `ui/shell/mod.rs` 29、`ui/shared/mod.rs` 1（数字为记录的行/处数）。
- `local-artifacts/recovery-report.txt`：`saves.rs` 仍有 `? -> 替换符` 的候选（4 candidates, seen 191）。
- 处置：已建立严格 UTF-8 校验（`scripts/Test-StrictUtf8.ps1`）、受控编辑（`scripts/Safe-EditFile.ps1`）、
  单文件恢复（`scripts/Restore-FileFromSnapshot.ps1`）与隔离自测（`scripts/Test-EncodingSafety.ps1`）；
  本轮不做批量修复，避免在并行编辑时互相覆盖。

### 分层

- `docs/design/SOURCE-LAYOUT.md` 定义五层加隔离区：
  L0 `contracts`、L1 `platform`+`data`、L2 `features`、L3 `ui`、L4 `app`+入口；依赖只允许向下。
- 现状：`ui` 约占代码 47%，`ui/pages/mod.rs`、`ui/shell/mod.rs` 等超大文件是首要拆分对象。
- 状态：约定草案（只读盘点产物），未改动 `src/`。

### 主题

- `docs/design/UI-SPEC.md` 3.9：主题定位与回退链为
  `launcher-settings.json.themeFile` → 候选 `theme-settings.json` → 文件内相对路径键 → 联网索引/`theme-cache` →
  内置素材 → 纯色底。
- 联网层只覆盖路径类六字段；颜色、字重、阴影恒取安装目录主题。
- 已知冲突：`src/ui/home.rs` 用平铺字符串切分猜资源，必须改为嵌套键解析并相对主题文件目录解析。

### 菜单

- `docs/design/UI-SPEC.md`：窗口栏右键弹出系统菜单（还原、移动、大小、最小化、最大化、关闭）。
- 页头低频动作收进「更多」菜单：启动参数、打开安装目录、切换游戏、检查更新、打开设置；菜单项需可键盘访问。
- 窄窗时游戏版本与统计行并入「更多」菜单。

### 成就

- `docs/acceptance/ACCEPTANCE.md` 的实机 Steam 读回：
  Cities: Skylines 135 条/22 解锁，Victoria 3 152/27，CK3 218/55；均带解锁时间与全球比例。
- `docs/acceptance/FEATURE-MATRIX.md` 中 ACH-01（本地化名称、描述与图标）为 PASS。
- 未实测：页面级 GUI 交互（搜索、筛选、切游戏、滚动、窄窗）；本机会话当时没有可交互桌面。

### 工坊 B1

- 现有证据能确认的：见上文「已验证」中的工坊源码核查。
- 「B1」这个里程碑标签在 `docs/` 与 `local-artifacts/` 的文本中没有书面定义，无法据此断言更早的覆盖范围。
- `docs/acceptance/FEATURE-MATRIX.md`：WS-01（浏览、搜索、筛选、排序、详情与依赖）PASS；
  STUDIO-04（打包与真实发布）PARTIAL，实机发布未执行；Victoria 3 订阅接口修复尚未复测。
- **快照限制**：现有快照只是某一时刻的原字节副本，能证明当时状态，不能证明更早历史覆盖。

### 恢复步骤

1. 单文件恢复（先确认目标当前哈希）：

   ```powershell
   scripts\Restore-FileFromSnapshot.ps1 -SnapshotDir local-artifacts\src-snapshot-20261219-115228 -RelativePath src\ui\pages\workshop\render.rs
   ```

2. 校验快照与当前源树：

   ```powershell
   scripts\Verify-SourceSnapshot.ps1 -SnapshotDir local-artifacts\src-snapshot-20261219-115228 -CheckSource
   ```

3. 全项目输入恢复：先备份当前状态，再从
   `local-artifacts/project-backup-20261219-115004/tree/` 按相对路径复制回仓库根目录。
   不要直接覆盖正在被其他 agent 编辑的文件。

4. 编码校验：

   ```powershell
   scripts\Test-StrictUtf8.ps1 -Path src -Detailed
   ```

### 覆盖范围与限制

- 备份位于仓库内的 `local-artifacts/`，不能防止整个磁盘或目录丢失；它是本地回退点，不是异地备份。
- `.git`、`target`、`dist`、运行数据、密钥和生成物不在备份内；Git 历史需由仓库自身保留。
- 快照是时刻点；并行编辑会造成漂移，恢复前必须用 `-ExpectedCurrentSha256` 或 `-CheckSource` 复核。
- 本日志在备份之后创建，因此不包含在 `project-backup-20261219-115004` 中。
- 沙箱限制：`git`、`rg` 因管道访问被拒；本记录中的 HEAD 来自 `.git` 元数据，文本检索使用 `Select-String`。
