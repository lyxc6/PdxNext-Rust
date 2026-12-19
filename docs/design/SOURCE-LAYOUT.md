# 源码布局索引

状态：2026-12-19 目录化后的维护索引。视觉以 `docs/design/UI-SPEC.md` 为准，改码流程以 `docs/planning/CODE-EDIT-PROTOCOL.md` 与 `AGENTS.md` 为准；本文件只回答“常见任务改哪里”和“后续怎么继续拆”。

## 常见任务 → 文件路径

| 任务 | 首选文件 |
| --- | --- |
| 导航顺序、分组、图标与标签 | `src/ui/shell/routes.rs`、`src/ui/shell/render/sidebar.rs` |
| 侧栏展开/折叠、指示条与悬停动效 | `src/ui/shell/state.rs`、`src/ui/shell/render/sidebar.rs`、`src/ui/shell/render/trait_impl.rs` |
| 品牌行、窗口按钮、标题栏 | `src/ui/shell/render/chrome.rs`、`src/ui/shell/window.rs` |
| 壳层路由渲染与页面淡入淡出 | `src/ui/shell/render/page.rs`、`src/ui/shell/home.rs` |
| `AppView` 字段与构造 | `src/ui/shell/state.rs`、`src/ui/shell/init.rs` |
| 启动、发现、加载与刷新动作 | `src/ui/shell/actions/discovery.rs`（含发现、启动与加载动作） |
| 存档保存、确认、播放集与更新动作 | `src/ui/shell/actions/saves.rs`、`navigation.rs`、`playsets.rs`、`updates.rs` |
| 首页原画、启动区与新闻/播放集切换 | `src/ui/shell/home.rs`、`src/ui/pages/home_page/{lifecycle,switcher,news,buttons,wordmark}.rs` |
| 设置表单状态与主题编辑 | `src/ui/pages/settings/{model,theme_model,inputs,theme_actions,controls}.rs` |
| 设置表单渲染与持久化动作 | `src/ui/pages/settings/{render,sections,form,actions,helpers}.rs` |
| 诊断采样、图表与环境信息 | `src/ui/pages/diagnostics/{actions,charts,runtime,storage,environment}.rs` |
| 诊断日志查看与筛选 | `src/ui/pages/diagnostics/{logs,log_actions}.rs` |
| MCP 服务、密钥、客户端与调用历史 | `src/ui/pages/mcp/{state,service,keys,editor,client,history}.rs` |
| 崩溃记录列表、证据与嫌疑 Mod | `src/ui/pages/crash/{lifecycle,list,detail,logs,suspects,actions}.rs` |
| 更新发现、下载、校验与安装 | `src/ui/pages/updates/{entry,lifecycle,download,sections}.rs` |
| 跨页共享控件与视觉 token | `src/ui/shared/`、`src/ui/design/theme.rs`；页面不得复制一套点击/焦点逻辑 |

## 已目录化页面

- Shell：`src/ui/shell/mod.rs` 仅声明与导出；动作在 `actions/`，渲染在 `render/`，状态/初始化在 `state.rs`、`init.rs`，窗口与导航在 `window.rs`、`routes.rs`。24 个文件，最大约 354 行。
- 设置：`src/ui/pages/settings.rs` + `pages/settings/`。12 个文件，最大 492 行。
- 诊断：`src/ui/pages/diagnostics.rs` + `pages/diagnostics/`。13 个文件，最大 499 行。
- 首页：`src/ui/pages/home_page.rs` + `pages/home_page/`，新闻模型仍通过 `#[path = "../home_news.rs"]` 复用。8 个文件，最大 453 行。
- MCP：`src/ui/pages/mcp.rs` + `pages/mcp/`。9 个文件，最大 359 行。
- 崩溃分析：`src/ui/pages/crash.rs` + `pages/crash/`。10 个文件，最大约 288 行。
- 更新：`src/ui/pages/updates.rs` + `pages/updates/`。8 个文件，最大 339 行。

其他页面由对应线维护：`pages/{saves,achievements,workshop,workshop_studio,mod_library,library,playsets,dlc}/` 采用相同原则，不在本索引重复登记内部细节。

## 后续拆分约定

1. 使用正常 Rust 子模块；页面保留 `page.rs` 作为模块根，子文件放同名目录，例如 `settings.rs` + `settings/actions.rs`。不要再创建 `settings/mod.rs` 与旧 `settings.rs` 并存。
2. 模块根只做文档、`mod` 声明和稳定入口再导出；`mod.rs` 同样只做入口/导出。业务类型、状态和实现分别落在职责文件。
3. 以功能内聚分组，经验区间为每文件 200–500 行；超过 800 行优先继续拆。单个超长函数可独立成文件，但不要机械按固定行数切断方法体。
4. 一个文件可包含相邻小函数；不要为了行数把同一业务流程拆散。共享少量格式/布局函数放 `helpers.rs`，共享外部导入放 `prelude.rs`，测试放 `tests.rs`。
5. 子模块之间访问原同模块私有项时，优先 `pub(super)` 或 `pub(in crate::ui::pages::… )`；只有确实跨产品层调用才用 `pub(crate)`，禁止批量放宽可见性。
6. 公共模块入口只再导出调用方真正使用的符号。内部类型/字段保持最小可见性；拆分不得改变事件 ID、键盘路径、布局、业务语义或测试断言。
7. 优先用 `self` 上的方法或同级函数；跨模块调用只引用已存在的 `pub(super)` 项。不得通过复制逻辑、`include!` 或重新绑定点击/焦点来规避模块边界。
8. 结构拆分与功能改动分开验收；每批先建立含未跟踪文件的 `src` 快照并记录清单哈希，逐文件用 `scripts/Safe-EditFile.ps1` 预哈希写入，写入前后运行 `scripts/Test-StrictUtf8.ps1`。
9. 非构建线只用只读语法检查（`rustfmt --edition 2024 --emit stdout <file>` 并丢弃输出）；统一 Cargo 检查/构建由当轮唯一构建者串行执行，使用主 `target`、`-j 2 --locked`。
10. 拆分完成后必须跑 `cargo check --tests` 和相关回归；新增未使用导入应删除，不用 `allow` 压制，也不运行全库 `cargo fix`。
