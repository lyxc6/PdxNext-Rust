# 源码布局索引

状态：2026-12-21 统一目录化与共享层收敛后的维护索引。视觉以 `docs/design/UI-SPEC.md` 为准，改码流程以 `docs/planning/CODE-EDIT-PROTOCOL.md` 与 `AGENTS.md` 为准；本文件回答“常见任务改哪里”和“目录/模块约定”。

## 常见任务 → 文件路径

| 任务 | 首选文件 |
| --- | --- |
| 导航顺序、分组、图标与标签 | `src/ui/shell/routes.rs`、`src/ui/shell/render/sidebar.rs` |
| 侧栏展开/折叠、指示条与悬停动效 | `src/ui/shell/state.rs`、`src/ui/shell/render/sidebar.rs`、`src/ui/shell/render/trait_impl.rs` |
| 品牌行、窗口按钮、标题栏 | `src/ui/shell/render/chrome.rs`、`src/ui/shell/window.rs` |
| 壳层公共导入（原 `shared.rs`） | `src/ui/shell/prelude.rs` |
| 壳层路由渲染与页面淡入淡出 | `src/ui/shell/render/page.rs`、`src/ui/shell/home.rs` |
| `AppView` 字段与构造 | `src/ui/shell/state.rs`、`src/ui/shell/init.rs` |
| 启动、发现、加载与刷新动作 | `src/ui/shell/actions/discovery.rs` |
| 存档保存、确认、播放集与更新动作 | `src/ui/shell/actions/{saves,navigation,playsets,updates}.rs` |
| 首页原画、启动区与新闻/播放集切换 | `src/ui/shell/home.rs`、`src/ui/pages/home_page/{mod,lifecycle,switcher,news,buttons,wordmark}.rs` |
| 设置表单状态与主题编辑 | `src/ui/pages/settings/{mod,model,theme_model,inputs,theme_actions,controls}.rs` |
| 设置表单渲染与持久化动作 | `src/ui/pages/settings/{render,sections,form,actions,helpers}.rs` |
| 诊断采样、图表与环境信息 | `src/ui/pages/diagnostics/{mod,actions,charts,runtime,storage,environment}.rs` |
| 诊断日志查看与筛选 | `src/ui/pages/diagnostics/{logs,log_actions}.rs` |
| MCP 服务、密钥、客户端与调用历史 | `src/ui/pages/mcp/{mod,state,service,keys,editor,client,history}.rs` |
| 崩溃记录列表、证据与嫌疑 Mod | `src/ui/pages/crash/{mod,lifecycle,list,detail,logs,suspects,actions}.rs` |
| 更新发现、下载、校验与安装 | `src/ui/pages/updates/{mod,entry,lifecycle,download,sections}.rs` |
| Mod 库（已移除 `_b` 遗留后缀） | `src/ui/pages/mod_library/{mod,page,panel,detail,cover,layout,plan,actions,selection_actions,helpers,translation}.rs` |
| 创意工坊渲染（已移除 `render_` 冗余前缀） | `src/ui/pages/workshop/render/{browse,comments,detail,media,shared,tests}.rs` |
| Mod 创作（Workshop Studio） | `src/ui/pages/workshop_studio/{mod,render_editor,render_publish,actions_edit,actions_publish,state,workflow,tests}.rs` |
| 跨页共享控件与视觉 token | `src/ui/shared/{mod,controls,select,search_suggest,tab_swap}.rs`、`src/ui/design/theme.rs` |
| 页面级业务共享辅助（依赖 `AppView`/`GameInstallation`） | `src/ui/pages/shared_page.rs`（纯控件已上移至 `src/ui/shared/controls.rs`） |

## 统一目录约定

1. **一个页面一个目录（`foo/mod.rs`）**：`src/ui/pages/` 下所有页面统一使用 `pages/<name>/mod.rs` 作为模块根，不再混用 `<name>.rs` + `<name>/` 并排风格。当前 15 个页面目录全部对齐：
   `accounts`、`achievements`、`crash`、`diagnostics`、`dlc`、`home_page`、`library`、`mcp`、`mod_library`、`playsets`、`saves`、`settings`、`updates`、`workshop`、`workshop_studio`。
2. **模块根只做声明与导出**：`mod.rs` 只放文档注释、`mod` 声明和对外再导出；业务类型、状态和实现落在职责子文件中。
3. **禁止冗余前缀与单测试文件目录**：
   - 子目录已经表达职责时，文件不再重复目录前缀（如 `workshop/render/browse.rs`，而非 `render_browse.rs`）。
   - 单个测试文件直接放同级（如 `library/render_tests.rs`、`shell/render/sidebar_tests.rs`），不单独建子目录。
4. **三个 “shared” 职责清晰分离**：
   - `src/ui/shared/`：全局纯 UI 控件薄封装（`kit_button`、`kit_icon_button`、`kit_switch`、`kit_select`、`tab_bar`、`segmented_group`、`segment_item`、`segmented_choice`、`dense_button`、`page_motion`、`empty_state`、`loading_state`、`error_state`、`confirm_modal`、`info_banner` 等）。
   - `src/ui/pages/shared_page.rs`：依赖 `AppView` 或游戏域对象的页面级辅助函数（如 `page_shell`、`no_game_empty`、`game_detail_art`）。
   - `src/ui/shell/prelude.rs`：壳层内部公共导入集合（原 `src/ui/shell/shared.rs`）。
5. **交互控件与颜色 token 统一**：
   - 业务页面优先调用 `src/ui/shared/` 薄封装，其次官方 `gpui-kit 0.11.0` 控件；不再绕过 `kit_button` / `kit_switch` / `tab_bar` 各自包一套样式。
   - 非 `src/ui/design/`、非测试代码中不保留 `gpui::rgb(0x...)` / `gpui::rgba(0x...)` 字面量；遮罩/玻璃/首页主按钮等统一从 `src/ui/design/theme.rs` 读取语义 token，透明色使用 `gpui::transparent_black()`。
6. **后续拆分目标**：经验区间为每文件 200–500 行，超过 800 行优先按内聚职责继续拆（当前最大文件集中在 `workshop/catalog_data.rs`、`crash/`、`ui/home.rs`、`playsets/render.rs`、`workshop_studio/render_editor.rs`）。
7. **可见性与安全改码**：子模块间优先 `pub(super)`，仅跨层调用使用 `pub(crate)`；每批验证先跑受影响模块检查与测试，保持 UTF-8 和原换行。
