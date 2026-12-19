# Shared Store 接入说明（给更新线 01a28634-9880）

主线已接通 `AppView` 共享 Store，并把 `last-install.txt` 的消费切到 SQLite。
本文件是句柄用法与就绪信号，不需要读旧对话。

## 句柄

`src/app_data.rs`（已由 `src/lib.rs` 导出）：

```rust
// 每个进程、每个数据根只打开一次；GUI 与 MCP 指向同一个 pdxnext.sqlite。
let data = pdxnext_rust::app_data::AppData::open(&data_root)?;
let store = data.store();        // Store：read / write_tx / repos()
let repos = data.repos();        // StoreRepos：settings、updates、images、...

// 只要仓库、不需要 AppData 包装时：
let repos = pdxnext_rust::app_data::shared_repos(&data_root)?;
let updates = repos.updates;
```

`AppView` 已经持有 `app_data: Option<AppData>`，页面直接用
`this.app_data.as_ref().map(|data| data.repos())`，不要自己再 `Store::open`。

## 就绪信号

- `shared_store` / `AppData::open` 返回即表示 schema 已建立，且每个可运行的旧
  JSON 导入事务都已提交。
- 按域核对：`pdxnext_rust::app_data::store_ready(&data_root, "updates-last-install")`
  返回 `Some(true)` 表示该域已 `done`（或同源 `skipped`），可以消费。
- 失败时返回 `Some(false)`：`last-install.txt` 原样保留，下次启动重试；
  页面不得改读旧文件绕过。

## 一次性安装结果

```rust
// 只预览，不消费：
let preview = repos.updates.latest_unconsumed_result()?;

// 原子消费一次：
if let Some((ok, detail)) = repos.updates.consume_result()? {
    // 显示成功/失败
}
```

`src/updates/installation.rs` 的 `read_install_result` / `take_install_result`
已改为走上面两个接口；`src/ui/pages/updates.rs` 不再判断
`pdxnext.sqlite` 是否存在，也不再重命名旧文件。

## 更新页其余可用接口

`UpdateRepo` 已提供 `save_check`、`latest_check`、`begin_transfer`、
`active_transfer`、`update_transfer`、`fail_transfer`、`mark_ready`、
`find_ready`、`list_packages`、`packages_for`、`invalidate_package`、
`remove_package`、`record_handoff`、`push_result`。下载包本体仍在磁盘，
数据库只存元数据。

## 性能设置（设置线）

`SettingsRepo` 已提供 `performance()`、`save_performance()`、
`set_performance_preset()`、`reset_performance()`：模型仍是
`src/settings/performance.rs` 的 `PerformanceSettings`，Store 只负责在
`settings` 文档里原子替换 `performance` 子树（不重复定义字段）。
用法见 `STORE-REPOSITORY-USAGE.md` 的“设置 / 偏好 / 窗口状态”一节。

## 自定义主题（设置线 / 主线）

`ThemeRepo`（`repos.themes`）提供 `list`、`get`、`create`、`upsert`、`delete`、
`select`、`selected`、`selected_id`、`clear_selection`。模型是
`CustomTheme { id, name, mode, colors }`，颜色统一为 `#hex`。当前选择只持久化 id；
删除当前主题、id 悬空或行损坏时 `selected()` 返回 `None`（使用内置主题）。
字段与示例见 `STORE-REPOSITORY-USAGE.md` 的“自定义主题”一节。

## 尚未切换

- 更新页的检查/下载/安装状态目前仍走既有内存与文件逻辑，`SettingsStore`
  仍是 JSON；按数据库负责人发布的 DAO 逐个切换，切换前禁止双写。
- 构建只由主线执行：`cargo build -j 2 --release --locked` /
  `cargo test --release --locked -j 2`，不要另开构建线。
