# 开发启动与项目清理规范

本页规定 PdxNext-Rust 的标准启动入口、`local-artifacts/` 目录分区与三级清理命令，方便日常开发和定期释放磁盘空间。

## 1. 启动方式（3 个标准入口）

| 场景 | 命令 / 操作 | 数据根 | 说明 |
| --- | --- | --- | --- |
| 断点调试 | VS Code 按 `F5`（`PdxNext 开发版`） | `local-artifacts/dev-data` | 走 `preLaunchTask` 先编译再启动 `target/debug/pdxnext-rust.exe` |
| 日常预览（推荐） | `cargo xtask run` | `local-artifacts/dev-data` | 加锁编译并发布到 `local-artifacts/preview/`，不覆盖正在运行的 exe，支持 `cargo xtask rollback run` |
| 热重启开发 | `cargo xtask dev` | `local-artifacts/dev-data` | 监听文件改动自动重建并重启预览 |
| 正式/独立运行 | `.\target\release\pdxnext-rust.exe` | `%LOCALAPPDATA%\PdxNext-Rust\data` | 正式数据根，或通过 `--data-root <path>` / `PDXNEXT_DATA_ROOT` 覆盖 |

隔离验证时统一传入 `--data-root local-artifacts/qa/<任务名>`，例如：

```powershell
cargo xtask run -- --data-root local-artifacts/qa/smoke
```

> 禁止在仓库根目录散落一次性启动脚本或数据目录。

## 2. `local-artifacts/` 二级目录分区

所有不入库的本地文件统一按「保留区」和「可清区」存放，避免混放导致清理时人工甄别。

### 保留区（严禁批量清理）

| 目录 | 用途 |
| --- | --- |
| `local-artifacts/dev-data/` | 日常开发数据根（`.vscode/launch.json` 与 `xtask` 默认指向） |
| `local-artifacts/sdk/` | 本地固定 SDK（如 `pdx-sdk`） |
| `local-artifacts/reference/` | 外部只读参考仓库（如 `skyve-cs2-reference`、`skyve-reference`） |
| `local-artifacts/backups/` | 手工编辑备份（`edit-backups`）与源码快照（`src-snapshot-*`） |
| `local-artifacts/scripts/` | 保留的本地辅助脚本 |

> `skyve-cs2-reference`、`skyve-reference` 若因 `.git` 权限/占用暂留在 `local-artifacts/` 根下，同样按保留区对待，待无占用时移入 `local-artifacts/reference/`。

### 可清区（按清理档位清空）

| 目录 | 用途 |
| --- | --- |
| `local-artifacts/preview/` | `cargo xtask run/dev` 发布的版本化预览 exe 及 `preview-state.json` |
| `local-artifacts/qa/` | 所有 QA 验证目录、隔离测试数据根、性能采样输出 |
| `local-artifacts/logs/` | 临时崩溃/启动日志（`*.log`、`*.err`） |
| `local-artifacts/tmp/` | 临时下载（HTML/JSON）、临时构建目录、一次性脚本输出 |
| `local-artifacts/xtask/` | `xtask` 的 OS 锁文件（`build.lock`、`dev.lock`） |

其他约定：
- 验收截图放 `evidence/screenshots/`（不入库，中清会清空内部文件）。
- 需要保留的 QA 报告放 `evidence/qa/`（不被清理命令触碰）。

## 3. 清理分级规范（默认 dry-run，加 `--apply` 才删）

| 档位 | 检查（只读列出） | 执行删除 | 清理范围 | 保留内容 |
| --- | --- | --- | --- | --- |
| 轻清（日常） | `cargo xtask clean` | `cargo xtask clean --apply` | `local-artifacts/preview/` 中过期 preview exe | 当前、回滚、待定、运行中预览 exe |
| 中清（每周 / 盘紧） | `cargo xtask clean --deep` | `cargo xtask clean --deep --apply` | 轻清 + `target/debug/build/pdxnext-rust`、`target/debug/incremental`、`local-artifacts/{qa,logs,tmp}`、`evidence/screenshots/*` | 第三方依赖编译缓存、`dev-data`、`sdk`、`reference`、`backups`、`scripts`、`evidence/qa` |
| 重清（大版本 / 发布后） | `cargo xtask clean --all` | `cargo xtask clean --all --apply` | 中清 + `target/release`、`xtask/target`、`installer/target`、`dist` | 源码、Git、保留区、第三方 debug 依赖缓存（`xtask` 自身运行中的 exe 自动跳过） |

也可以直接从 VS Code 的 **终端 -> 运行任务**（`Tasks: Run Task`）里选择对应任务：
- `PdxNext: 编译开发版`（默认构建任务）
- `PdxNext: 启动预览 (xtask run)`
- `PdxNext: 清理检查 (中清 dry-run)`
- `PdxNext: 清理执行 (中清 --apply)`
- `PdxNext: 清理检查 (重清 --all dry-run)`
- `PdxNext: 清理执行 (重清 --all --apply)`

## 4. 分支与发版规范（硬性红线）

### 分支职责

- **`dev`**：唯一日常开发分支，允许分批提交未完成或待验收的功能。
- **`main`**：只接收完整验收后的稳定版本，**所有正式 Release 必须从 `main` 发出**。

### 标准发版顺序（缺一不可）

1. **在 `dev` 完成准备**：功能验证通过、更新 `Cargo.toml` / `Cargo.lock` / `README.md` / `docs/releases/vX.Y.Z.md`，按明确路径提交。
2. **合并到 `main`**：获用户授权后，将 `dev` 合并到 `main`（优先 `git merge --ff-only dev`）并推送 `origin/main`。
3. **在 `main` 上打 tag**：`git tag vX.Y.Z` 并推送 `origin vX.Y.Z`。
4. **打包与校验**：使用受控正式 SDK 输入打包，必须通过 `.github\scripts\Verify-ReleaseArtifacts.ps1 -Version X.Y.Z`（校验安装包、便携 ZIP、`update.json`、`SHA256SUMS.txt` 与运行时元数据）。
5. **先草稿、再正式发布**：先创建 Draft Release 核对资产与说明；只有获用户明确授权后，才取消草稿并标记为 `latest` 正式版。
6. **切回 `dev`**：继续日常开发。

### 明确禁止

- 禁止直接在 `dev` 分支上打正式发布 tag 或发布正式 GitHub Release。
- 禁止绕过 `Verify-ReleaseArtifacts.ps1` 将开发来源包（`development: true`）标记为正式 Release / `latest`。
- 禁止未获授权就推送远端分支、发布正式版、修改仓库可见性或强推（`--force`）。
- 仓库公开前必须先核查历史标签、敏感信息与第三方 SDK 分发边界。

## 5. 为什么 `target/debug/build/pdxnext-rust` 会膨胀

每次修改集成测试或主包构建配置后，Cargo 会在 `target/debug/build/pdxnext-rust/` 下生成新的哈希目录并保留 `.pdb`（单个约 200～400 MB）。定期执行 `cargo xtask clean --deep --apply` 即可回收几十 GB，且保留 `gpui`、`windows` 等第三方依赖的编译缓存。
