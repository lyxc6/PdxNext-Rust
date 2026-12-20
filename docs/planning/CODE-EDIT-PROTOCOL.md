# 高风险编辑与单文件恢复（按需使用）

日常局部修改遵循 [项目规则](../../AGENTS.md)，无需全量快照、逐文件登记或运行脚本。未提交和未跟踪内容可能无法从 Git 恢复。单文件有覆盖风险时，先备份原字节，用第 4 节的预改哈希方式（-ExpectedSha256）保护写入。只有需要整批回滚保障时才使用下方完整流程。快照仅用于恢复。

## 0. 批量保护流程

- 每批次一次快照，内部共享；没有可校验的快照不改码，不重复创建或全量验证。
- 禁止默认编码覆盖。读写一律显式 UTF-8（原文件有 BOM 才保留 BOM），或直接按字节读写。
- 单文件、可校验、可回滚：每个文件改前有哈希，改后有校验，失败可单文件恢复。
- 不用 Cargo 之外的隐式重写；格式化/批量脚本也必须遵守本协议。

## 1. 批改前快照

每批次在 `local-artifacts/` 下建立一次可复用的 `src` 原字节快照（不覆盖旧快照）：

```powershell
scripts\New-SourceSnapshot.ps1 -Reason '改码前快照：<任务说明>'
```

- 快照是递归全量字节复制，包含未跟踪文件（git 不可用时无法区分跟踪状态，全量复制是其超集）。
- 生成 `MANIFEST.sha256`、`MANIFEST.sha256.sha256` 与 `SNAPSHOT-INFO.txt`。
- **记录清单哈希**（`MANIFEST.sha256.sha256` 的内容）到交接记录，作为本轮批改的基线。

批次开始时核对一次源树未漂移；同一快照不重复校验：

```powershell
scripts\Verify-SourceSnapshot.ps1 -SnapshotDir local-artifacts\src-snapshot-<时间戳> -CheckSource
```

## 2. 批改前清单

每个待改文件先登记一行：`相对路径`、`当前 SHA256`、`目标内容文件`。
清单哈希沿用本批次快照；同批内不重做快照。后续变化和新增文件在首次写入前补单文件备份。

## 3. 禁止默认编码覆盖

- 禁止不带 `-Encoding` 的 `Set-Content` / `Out-File` / `>` / `>>` 回写源码。
- 禁止 `Get-Content` 读入再回写（会丢失 BOM、换行风格和原始字节）。
- 必须使用 `[System.IO.File]::ReadAllBytes` / `WriteAllBytes`，或本协议的工具脚本。
- 需要写文本时显式指定 `[System.Text.UTF8Encoding]::new($false, $true)`（严格、无 BOM）。

## 4. 逐文件校验与并发变更阻止

用 `Safe-EditFile.ps1` 修改单个文件，必须提供预改哈希（直接给哈希或从快照清单取）：

```powershell
scripts\Safe-EditFile.ps1 -Path src\foo.rs -SnapshotDir local-artifacts\src-snapshot-<时间戳> -RelativePath src/foo.rs -ContentFile new-foo.rs
```

- 当前哈希 ≠ 预改哈希时立即拒绝覆盖（说明文件被并发修改）。
- 写入前在目标同目录生成临时文件，再次核对哈希后才原子替换。
- 写后校验最终哈希与严格 UTF-8，并把旧字节备份到 `local-artifacts/edit-backups/`。
- Safe-EditFile 已自动完成预哈希核对、并发拒写、写后哈希与严格 UTF-8 校验；不要手工重复，缺项合在一次调用补做。

## 5. 严格 UTF-8 校验

```powershell
scripts\Test-StrictUtf8.ps1 -Path src -Detailed
```

判定为失败的情形：非法 UTF-8 序列、UTF-8 BOM（未显式允许）、UTF-16/32 BOM、NUL 字节、U+FFFD 替换符。
同时统计中文字符与直/弯引号数量，便于确认没有损坏。每次写入前后各校验一次，不循环打印哈希或日志。

## 6. 单文件安全恢复

某个文件损坏时，只恢复该文件：

```powershell
scripts\Restore-FileFromSnapshot.ps1 -SnapshotDir local-artifacts\src-snapshot-<时间戳> -RelativePath src\foo.rs
```

- 先校验快照文件与其清单哈希一致，再备份当前文件，最后原子恢复并校验。
- 可用 `-ExpectedCurrentSha256` 防止覆盖期间发生的并发修改。
- 不做整目录回滚；整树回滚会掩盖其他并行改动。

## 7. 隔离测试

```powershell
scripts\Test-EncodingSafety.ps1 -Keep
```

- 只在 `local-artifacts/` 的临时目录中运行，覆盖中文、直引号、弯引号。
- 覆盖：严格校验、快照与校验、受控编辑、并发变更拒绝、单文件恢复、字节一致性。
- 不触碰 `src/`，不运行 Cargo。

## 8. 交接记录模板

```
快照目录：local-artifacts/src-snapshot-<时间戳>
清单哈希：<MANIFEST.sha256.sha256>
修改文件：
  - src/foo.rs  前 <hash>  后 <hash>  备份 local-artifacts/edit-backups/<file>
校验输出：scripts\Test-StrictUtf8.ps1 通过（n 文件）
恢复命令：scripts\Restore-FileFromSnapshot.ps1 -SnapshotDir <快照> -RelativePath src/foo.rs
```
